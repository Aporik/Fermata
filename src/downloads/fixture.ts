import type {
  DownloadEventDto,
  ItemId,
  LanguageModel,
  ModelState,
  PartDto,
  SingingJob,
} from "../desktop/bindings";
import type { DownloadsSource } from "./source";

const models: Omit<LanguageModel, "state">[] = [
  {
    id: "small",
    name: "Hy-MT3 1.8B",
    size: 1_348_432_160,
    memory: 1.5e9,
    recommended: true,
    lacks: null,
  },
  // As on a PC whose GPU is too small.
  {
    id: "large",
    name: "Hy-MT3 7B",
    size: 5_145_531_232,
    memory: 5.3e9,
    recommended: false,
    lacks: 8e9,
  },
];

/** How the model that recognizes speech can stand. */
const speechStates: Record<string, ModelState> = {
  absent: { kind: "absent" },
  checking: { kind: "downloading", retrying: false, percent: null },
  downloading: { kind: "downloading", retrying: false, percent: 34 },
  retrying: { kind: "downloading", retrying: true, percent: null },
};

/** Pretends to download, then fails, because the preview cannot write an Archive. */
export function downloadsFixture(
  show: {
    /** Saves that wait for a sign-in. */
    blocked?: boolean;
    /** Models that can only be read again. */
    modelsFail?: boolean;
    /** The models stand at steps of a download. */
    modelsComing?: boolean;
    /** The model was chosen on another GPU. */
    gpuLost?: boolean;
    /** A name of `speechStates`. Without one the model is installed. */
    speech?: string | null;
  } = {},
): DownloadsSource {
  let modelReads = 0;
  let emit: (event: DownloadEventDto) => void = () => {};
  const timers = new Map<string, number>();
  const size = 48_000_000;
  const length = 4436;
  function fail(item: ItemId, chat: boolean) {
    emit({
      item,
      chat,
      status: {
        state: "failed",
        reason: "storage",
        detail: "미리보기에서는 다운로드하지 않아요.",
        quality: chat ? null : { kind: "best" },
      },
    });
  }
  function pretend(item: ItemId, part: PartDto) {
    let received = 0;
    const timer = window.setInterval(() => {
      received += 6_000_000;
      if (received < size) {
        emit({ item, chat: false, status: { state: "downloading", part, received, size } });
        return;
      }
      window.clearInterval(timer);
      timers.delete("save:" + item);
      fail(item, false);
    }, 400);
    timers.set("save:" + item, timer);
  }
  /** A chat replay moves through the broadcast a few minutes a page. */
  function pretendChat(item: ItemId) {
    let reached = 0;
    const timer = window.setInterval(() => {
      reached += 300;
      if (reached < length) {
        emit({ item, chat: true, status: { state: "chat", reached, length } });
        return;
      }
      window.clearInterval(timer);
      timers.delete("chat:" + item);
      fail(item, true);
    }, 400);
    timers.set("chat:" + item, timer);
  }
  let automatic = true;
  let used: string | undefined = show.gpuLost ? "large" : "small";
  let throughApi = false;
  /** When the download of each model started. One that is over is installed. */
  const started = new Map([[used, 0]]);
  const steps = new Map<string, LanguageModel["state"]>([
    ["small", { kind: "downloading", retrying: false, percent: null }],
    ["large", { kind: "downloading", retrying: true, percent: null }],
  ]);
  function stateOf(id: string): LanguageModel["state"] {
    if (show.modelsComing) return steps.get(id) ?? { kind: "absent" };
    const since = started.get(id);
    if (since === undefined) return { kind: "absent" };
    const percent = Math.floor((Date.now() - since) / 300);
    return percent < 100
      ? { kind: "downloading", retrying: false, percent }
      : { kind: "installed" };
  }
  let speech: ModelState | { since: number } = speechStates[show.speech ?? ""] ?? {
    kind: "installed",
  };
  function speechState(): ModelState {
    if ("kind" in speech) return speech;
    const percent = Math.floor((Date.now() - speech.since) / 100);
    return percent < 100
      ? { kind: "downloading", retrying: false, percent }
      : { kind: "installed" };
  }
  let api: { address: string; keyed: boolean; model: string } | null = null;
  let checks = 0;
  const served = ["gemma-4-12b-it", "gemma-4-e4b-it", "qwen4-14b-instruct"];
  const analysis = new Map<ItemId, { job: SingingJob; start: number }>();
  return {
    // Every other item, so that both names show.
    itemHasChat: async (item) => Number(item) % 2 === 1,
    singingInputs: async (item) => [
      {
        version: null,
        primary: false,
        available: true,
        result:
          analysis.get(item)?.job.stage.state === "done"
            ? { modelVersion: 2, audio: { duration: 240, spans: [{ start: 15, end: 190 }] } }
            : null,
      },
    ],
    analyzeSinging: async (item, version) => {
      analysis.set(item, {
        start: Date.now(),
        job: { item, version, duration: 240, stage: { state: "queued" } },
      });
    },
    singingJobs: async () => ({
      prefetch: null,
      jobs: Array.from(analysis.values(), ({ job, start }) => {
        const seconds = Math.floor((Date.now() - start) / 100);
        if (job.stage.state !== "cancelled")
          job.stage = seconds >= 240 ? { state: "done", songs: 1 } : { state: "running", seconds };
        return structuredClone(job);
      }),
    }),
    cancelSinging: async (item) => {
      const entry = analysis.get(item);
      if (entry) entry.job.stage = { state: "cancelled" };
    },
    dismissSinging: async (items) => items.forEach((item) => analysis.delete(item)),
    automaticDetection: async () => automatic,
    setAutomaticDetection: async (on) => {
      automatic = on;
    },
    languageModels: async () => {
      if (show.modelsFail && modelReads++ < 2) throw new Error("os error 5 (os error 5)");
      const found = models.map((entry) => ({ ...entry, state: stateOf(entry.id) }));
      used ??= found.find(({ state }) => state.kind === "installed")?.id;
      const installed = found.some(({ id, state }) => id === used && state.kind === "installed");
      return {
        models: found,
        selected: throughApi || !installed ? null : (used ?? null),
        api: api && { ...api, selected: throughApi },
      };
    },
    downloadLanguageModel: async (id) => {
      started.set(id, Date.now());
    },
    cancelLanguageModel: async (id) => {
      if (stateOf(id).kind === "downloading") started.delete(id);
    },
    removeLanguageModel: async (id) => {
      started.delete(id);
      if (used === id) used = undefined;
    },
    chooseLanguageModel: async (id) => {
      used = id;
      throughApi = false;
    },
    chooseLanguageApi: async () => {
      throughApi = true;
    },
    speechModel: async () => ({
      name: "Haas-ja v1.5",
      size: 604_981_901,
      memory: 1.2e9,
      state: speechState(),
    }),
    downloadSpeechModel: async () => {
      speech = { since: Date.now() };
    },
    cancelSpeechModel: async () => {
      if (speechState().kind === "downloading") speech = { kind: "absent" };
    },
    removeSpeechModel: async () => {
      speech = { kind: "absent" };
    },
    // Refuses the key `wrong` and names that are not in its list.
    connectLanguageApi: async (address, key, name) => {
      const check = ++checks;
      await new Promise((resolve) => setTimeout(resolve, 800));
      if (check !== checks) return { problem: "unusable", models: [] };
      if (!URL.canParse(address)) return { problem: "address", models: [] };
      if (key === "wrong") return { problem: "key", models: [] };
      if (!served.includes(name)) return { problem: "model", models: served };
      const keyed = key !== null || (api?.keyed ?? false);
      api = { address, keyed, model: name };
      throughApi = true;
      return { problem: null, models: served };
    },
    stopApiCheck: async () => {
      checks += 1;
    },
    forgetApi: async () => {
      api = null;
    },
    save: async (item, quality) => {
      pretend(item, quality.kind === "audio" ? "audio" : "video");
    },
    saveChat: async (item) => {
      pretendChat(item);
    },
    cancel: async (item) => {
      for (const chat of [false, true]) {
        const key = (chat ? "chat:" : "save:") + item;
        if (!timers.has(key)) continue;
        window.clearInterval(timers.get(key));
        timers.delete(key);
        const quality = chat ? null : ({ kind: "best" } as const);
        emit({ item, chat, status: { state: "cancelled", quality } });
      }
    },
    cancelChat: async (item) => {
      window.clearInterval(timers.get("chat:" + item));
      timers.delete("chat:" + item);
      emit({ item, chat: true, status: { state: "cancelled", quality: null } });
    },
    running: async () =>
      show.blocked
        ? ["1", "2", "5"].map((item) => ({
            item,
            chat: false,
            status: { state: "blocked", reason: "signInRequired", detail: "" },
          }))
        : [],
    subscribe: async (listener) => {
      emit = listener;
    },
    promotions: async () => [],
    subscribePromotions: async () => {},
  };
}
