import type { DownloadEventDto, ItemId, PartDto } from "../desktop/bindings";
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
  return {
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
