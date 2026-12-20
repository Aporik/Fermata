import type {
  DownloadEventDto,
  ItemId,
  PartDto,
  SingingJob,
  SummaryJob,
  TranscriptJob,
} from "../desktop/bindings";
import type { DownloadsSource } from "./source";

/** Pretends to download, then fails, because the preview cannot write an Archive. */
export function downloadsFixture(showProgress: boolean): DownloadsSource {
  let emit: (event: DownloadEventDto) => void = () => {};
  const timers = new Map<ItemId, number>();
  const size = 48_000_000;
  function pretend(item: ItemId, part: PartDto) {
    let received = 0;
    const timer = window.setInterval(() => {
      received += 6_000_000;
      if (received < size) {
        // A chat replay's size is unknown until its last page.
        const known = part === "chat" ? null : size;
        emit({ item, status: { state: "downloading", part, received, size: known } });
        return;
      }
      window.clearInterval(timer);
      timers.delete(item);
      emit({
        item,
        status: {
          state: "failed",
          reason: "storage",
          detail: "미리보기에서는 Archive에 저장하지 않아요.",
        },
      });
    }, 400);
    timers.set(item, timer);
  }
  let automatic = true;
  let transcribing = true;
  let summarizing = true;
  const summaries = new Map<ItemId, { job: SummaryJob; start: number | null }>();
  const transcripts = new Map<ItemId, { job: TranscriptJob; start: number | null }>();
  if (showProgress) {
    summaries.set("talk", {
      start: null,
      job: {
        item: "talk",
        title: "주말 잡담 방송",
        regenerate: false,
        stage: { state: "running", chunks: 4 },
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
          else if (elapsed < 12) job.stage = { state: "running", chunks: elapsed - 6 };
          else if (elapsed < 15) job.stage = { state: "merging" };
          else job.stage = { state: "done", claims: 8 };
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
    save: async (item, quality) => {
      pretend(item, quality.kind === "audio" ? "audio" : "video");
    },
    saveChat: async (item) => {
      pretend(item, "chat");
    },
    cancel: async (item) => {
      window.clearInterval(timers.get(item));
      timers.delete(item);
      emit({ item, status: { state: "cancelled" } });
    },
    running: async () => [],
    subscribe: async (listener) => {
      emit = listener;
    },
  };
}
