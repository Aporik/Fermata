import type { DownloadEventDto, ItemId, PartDto, SingingJob } from "../desktop/bindings";
import type { DownloadsSource } from "./source";

/** Pretends to download, then fails, because the preview cannot write an Archive. */
export function downloadsFixture(): DownloadsSource {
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
    singingJobs: async () =>
      Array.from(analysis.values(), ({ job, start }) => {
        const seconds = Math.floor((Date.now() - start) / 100);
        if (job.stage.state !== "cancelled")
          job.stage = seconds >= 240 ? { state: "done", songs: 1 } : { state: "running", seconds };
        return structuredClone(job);
      }),
    cancelSinging: async (item) => {
      const entry = analysis.get(item);
      if (entry) entry.job.stage = { state: "cancelled" };
    },
    automaticDetection: async () => automatic,
    setAutomaticDetection: async (on) => {
      automatic = on;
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
