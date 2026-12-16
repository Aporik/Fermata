import type { DownloadEventDto, ItemId, PartDto } from "../desktop/bindings";
import type { DownloadsSource } from "./source";

/** Pretends to download, then fails, because the preview cannot write an Archive. */
export function downloadsFixture(): DownloadsSource {
  let emit: (event: DownloadEventDto) => void = () => {};
  const timers = new Map<ItemId, number>();
  const size = 48_000_000;
  return {
    save: async (item, quality) => {
      const part: PartDto = quality.kind === "audio" ? "audio" : "video";
      let received = 0;
      const timer = window.setInterval(() => {
        received += 6_000_000;
        if (received < size) {
          emit({ item, status: { state: "downloading", part, received, size } });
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
