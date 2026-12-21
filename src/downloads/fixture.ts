import type {
  ApiConnection,
  DownloadEventDto,
  ItemId,
  PartDto,
  SingingJob,
  SummaryJob,
  TranscriptJob,
} from "../desktop/bindings";
import type { DownloadsSource } from "./source";

const summaryModels = [
  { id: "e2b", name: "Gemma 4 E2B", size: 3_349_516_256, memory: 3.3e9, recommended: false },
  { id: "e4b", name: "Gemma 4 E4B", size: 5_154_941_280, memory: 5.3e9, recommended: true },
  { id: "12b", name: "Gemma 4 12B", size: 6_975_879_296, memory: 9e9, recommended: false },
].map((model) => ({ ...model, usable: true }));

/** Pretends to download, then fails, because the preview cannot write an Archive. */
export function downloadsFixture(showProgress: boolean): DownloadsSource {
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
        detail: "미리보기에서는 Archive에 저장하지 않아요.",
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
  let model = { selected: "e4b", chosen: 0 };
  let api: ApiConnection | null = null;
  let checks = 0;
  const served = ["gemma-4-12b-it", "gemma-4-e4b-it", "qwen4-14b-instruct"];
  const summaries = new Map<ItemId, { job: SummaryJob; start: number | null }>();
  const transcripts = new Map<ItemId, { job: TranscriptJob; start: number | null }>();
  if (showProgress) {
    summaries.set("talk", {
      start: null,
      job: {
        item: "talk",
        title: "주말 잡담 방송",
        regenerate: false,
        stage: { state: "segments", done: 4, total: 9 },
      },
    });
    transcripts.set("talk", {
      start: null,
      job: {
        item: "talk",
        title: "주말 잡담 방송",
        stage: { state: "model", retrying: false, percent: 62 },
      },
    });
  }
  const analysis = new Map<ItemId, { job: SingingJob; start: number }>();
  return {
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
        job: { item, version, title: "노래 방송", duration: 240, stage: { state: "queued" } },
      });
    },
    runningPromotion: async () =>
      showProgress
        ? {
            item: "live",
            title: "겨울 라이브 콘서트",
            stage: {
              state: "saving",
              version: "vod",
              status: {
                state: "downloading",
                part: "video",
                received: 1_037_400_000,
                size: 2_470_000_000,
              },
            },
          }
        : null,
    singingJobs: async () => ({
      prefetch: showProgress ? 34 : null,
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
    automaticDetection: async () => automatic,
    setAutomaticDetection: async (on) => {
      automatic = on;
    },
    transcriptGenerated: async (item) => transcripts.get(item)?.job.stage.state === "done",
    transcribe: async (item) => {
      const job: TranscriptJob = { item, title: "잡담 방송", stage: { state: "queued" } };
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
    automaticTranscription: async () => transcribing,
    setAutomaticTranscription: async (on) => {
      transcribing = on;
    },
    summarize: async (item, regenerate) => {
      const job: SummaryJob = {
        item,
        title: "주말 잡담 방송",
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
    automaticSummary: async () => summarizing,
    setAutomaticSummary: async (on) => {
      summarizing = on;
    },
    summaryModels: async () => {
      const percent = Math.floor((Date.now() - model.chosen) / 300);
      return {
        models: summaryModels,
        selected: api?.selected ? null : model.selected,
        download: percent < 100 && !api?.selected ? { retrying: false, percent } : null,
        api: structuredClone(api),
      };
    },
    chooseSummaryModel: async (id) => {
      model = { selected: id, chosen: Date.now() };
      if (api) api.used = api.selected = false;
    },
    chooseSummaryApi: async () => {
      if (api) api.used = api.selected = true;
    },
    // Refuses the key `wrong` and names that are not in its list.
    connectSummaryApi: async (address, key, name) => {
      const check = ++checks;
      await new Promise((resolve) => setTimeout(resolve, 800));
      if (check !== checks) return { problem: "unusable", models: [] };
      if (!URL.canParse(address)) return { problem: "address", models: [] };
      if (key === "wrong") return { problem: "key", models: [] };
      if (!served.includes(name)) return { problem: "model", models: served };
      const keyed = key !== null || (api?.keyed ?? false);
      api = { address, keyed, used: true, model: name, selected: true };
      return { problem: null, models: served };
    },
    stopSummaryApiCheck: async () => {
      checks += 1;
    },
    forgetSummaryApi: async () => {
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
        emit({ item, chat, status: { state: "cancelled" } });
      }
    },
    cancelChat: async (item) => {
      window.clearInterval(timers.get("chat:" + item));
      timers.delete("chat:" + item);
      emit({ item, chat: true, status: { state: "cancelled" } });
    },
    running: async () => [],
    subscribe: async (listener) => {
      emit = listener;
    },
  };
}
