import type {
  DownloadEventDto,
  ItemId,
  LanguageModel,
  ModelPurpose,
  PartDto,
  SingingJob,
  SummaryJob,
  TranscriptJob,
} from "../desktop/bindings";
import type { DownloadsSource } from "./source";

const models = {
  summary: [
    { id: "e2b", name: "Gemma 4 E2B", size: 3_349_516_256, memory: 3.3e9, recommended: false },
    { id: "e4b", name: "Gemma 4 E4B", size: 5_154_941_280, memory: 5.3e9, recommended: true },
    { id: "12b", name: "Gemma 4 12B", size: 6_975_879_296, memory: 9e9, recommended: false },
  ].map((model) => ({ ...model, lacks: null })),
  translation: [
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
  ],
} satisfies Record<ModelPurpose, Omit<LanguageModel, "state">[]>;

/** Pretends to download, then fails, because the preview cannot write an Archive. */
export function downloadsFixture(
  show: {
    /** Saves that wait for a sign-in. */
    blocked?: boolean;
    /** Models that can only be read again. */
    modelsFail?: boolean;
    /** The summary models stand at each step of a download. */
    modelsComing?: boolean;
    /** The translation model was chosen on another GPU. */
    gpuLost?: boolean;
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
  let transcribing = true;
  let summarizing = true;
  interface OnThisPc {
    used: string | undefined;
    api: boolean;
    /** When the download of each model started. One that is over is installed. */
    started: Map<string, number>;
  }
  const onThisPc: Record<ModelPurpose, OnThisPc> = {
    summary: {
      used: "e4b",
      api: false,
      started: new Map([
        ["e2b", Date.now()],
        ["e4b", 0],
      ]),
    },
    translation: show.gpuLost
      ? { used: "large", api: false, started: new Map([["large", 0]]) }
      : { used: "small", api: false, started: new Map([["small", 0]]) },
  };
  const arrived = (started: number) => Math.floor((Date.now() - started) / 300);
  const steps = new Map<string, LanguageModel["state"]>([
    ["e2b", { kind: "downloading", retrying: false, percent: 16 }],
    ["e4b", { kind: "downloading", retrying: false, percent: null }],
    ["12b", { kind: "downloading", retrying: true, percent: null }],
  ]);
  function stateOf(purpose: ModelPurpose, id: string): LanguageModel["state"] {
    if (show.modelsComing && purpose === "summary") return steps.get(id) ?? { kind: "absent" };
    const started = onThisPc[purpose].started.get(id);
    if (started === undefined) return { kind: "absent" };
    const percent = arrived(started);
    return percent < 100
      ? { kind: "downloading", retrying: false, percent }
      : { kind: "installed" };
  }
  let api: {
    address: string;
    keyed: boolean;
    names: Partial<Record<ModelPurpose, string>>;
  } | null = null;
  let checks = 0;
  const served = ["gemma-4-12b-it", "gemma-4-e4b-it", "qwen4-14b-instruct"];
  const summaries = new Map<ItemId, { job: SummaryJob; start: number | null }>();
  const transcripts = new Map<ItemId, { job: TranscriptJob; start: number | null }>();
  const analysis = new Map<ItemId, { job: SingingJob; start: number }>();
  return {
    itemResults: async (item) => ({
      // Every other item, so that both names show.
      chat: Number(item) % 2 === 1,
      transcript: transcripts.get(item)?.job.stage.state === "done",
    }),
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
    transcribe: async (item) => {
      const job: TranscriptJob = { item, stage: { state: "queued" } };
      transcripts.set(item, { job, start: Date.now() });
    },
    transcriptJobs: async () =>
      Array.from(transcripts.values(), ({ job, start }) => {
        if (start === null) return structuredClone(job);
        // Downloads the model first, then transcribes 600 seconds.
        const elapsed = (Date.now() - start) / 100;
        if (job.stage.state !== "cancelled")
          job.stage =
            elapsed < 30
              ? { state: "model", retrying: false, percent: Math.floor((elapsed * 100) / 30) }
              : elapsed >= 630
                ? { state: "done", segments: 120 }
                : { state: "running", seconds: elapsed - 30, total: 600 };
        return structuredClone(job);
      }),
    cancelTranscript: async (item) => {
      const entry = transcripts.get(item);
      if (entry) entry.job.stage = { state: "cancelled" };
    },
    dismissTranscripts: async (items) => items.forEach((item) => transcripts.delete(item)),
    automaticTranscription: async () => transcribing,
    setAutomaticTranscription: async (on) => {
      transcribing = on;
    },
    summarize: async (item, regenerate) => {
      const job: SummaryJob = {
        item,
        regenerate,
        stage: { state: "preparing" },
      };
      summaries.set(item, { job, start: Date.now() });
    },
    summaryJobs: async () =>
      Array.from(summaries.values(), ({ job, start }) => {
        if (start !== null && job.stage.state !== "cancelled") {
          const elapsed = Math.floor((Date.now() - start) / 1000);
          if (elapsed < 4) job.stage = { state: "model", retrying: false, percent: elapsed * 25 };
          else if (elapsed < 6) job.stage = { state: "preparing" };
          else if (elapsed < 12) job.stage = { state: "segments", done: elapsed - 6, total: 6 };
          else if (elapsed < 15) job.stage = { state: "overview" };
          else job.stage = { state: "done", sentences: 24 };
        }
        return structuredClone(job);
      }),
    cancelSummary: async (item) => {
      const entry = summaries.get(item);
      if (entry) entry.job.stage = { state: "cancelled" };
    },
    dismissSummaries: async (items) => items.forEach((item) => summaries.delete(item)),
    automaticSummary: async () => summarizing,
    setAutomaticSummary: async (on) => {
      summarizing = on;
    },
    languageModels: async (purpose) => {
      if (show.modelsFail && modelReads++ < 2) throw new Error("os error 5 (os error 5)");
      const here = onThisPc[purpose];
      const found = models[purpose].map((entry) => ({
        ...entry,
        state: stateOf(purpose, entry.id),
      }));
      here.used ??= found.find(({ state }) => state.kind === "installed")?.id;
      return {
        models: found,
        selected:
          here.api || !found.some(({ id, state }) => id === here.used && state.kind === "installed")
            ? null
            : (here.used ?? null),
        api: api && {
          address: api.address,
          keyed: api.keyed,
          used: onThisPc.summary.api || onThisPc.translation.api,
          model: api.names[purpose] ?? null,
          selected: here.api,
        },
      };
    },
    downloadLanguageModel: async (purpose, id) => {
      onThisPc[purpose].started.set(id, Date.now());
    },
    cancelLanguageModel: async (purpose, id) => {
      if (stateOf(purpose, id).kind === "downloading") onThisPc[purpose].started.delete(id);
    },
    removeLanguageModel: async (purpose, id) => {
      const here = onThisPc[purpose];
      here.started.delete(id);
      if (here.used === id) here.used = undefined;
    },
    chooseLanguageModel: async (purpose, id) => {
      Object.assign(onThisPc[purpose], { used: id, api: false });
    },
    chooseLanguageApi: async (purpose) => {
      onThisPc[purpose].api = true;
    },
    // Refuses the key `wrong` and names that are not in its list.
    connectLanguageApi: async (purpose, address, key, name) => {
      const check = ++checks;
      await new Promise((resolve) => setTimeout(resolve, 800));
      if (check !== checks) return { problem: "unusable", models: [] };
      if (!URL.canParse(address)) return { problem: "address", models: [] };
      if (key === "wrong") return { problem: "key", models: [] };
      if (!served.includes(name)) return { problem: "model", models: served };
      const keyed = key !== null || (api?.keyed ?? false);
      api = { address, keyed, names: { ...api?.names, [purpose]: name } };
      onThisPc[purpose].api = true;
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
