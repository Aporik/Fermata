import { createStore, onSettled } from "solid-js";
import type { DownloadEventDto, DownloadStatusDto, ItemId, QualityDto } from "../desktop/bindings";
import type { DownloadsSource } from "./source";

export type Downloads = ReturnType<typeof createDownloads>;

/** Follows every save. A running or failed save keeps its last state until the next one. */
export function createDownloads(options: {
  source: () => DownloadsSource;
  onSaved: (item: ItemId) => void;
  onError: (error: unknown) => void;
}) {
  const [states, setStates] = createStore<Record<ItemId, DownloadStatusDto>>({});
  function receive(event: DownloadEventDto) {
    const { item, status } = event;
    setStates((draft) => {
      if (status.state === "done" || status.state === "cancelled") delete draft[item];
      else draft[item] = status;
    });
    if (status.state === "done" || status.state === "mediaSaved") options.onSaved(item);
  }
  onSettled(() => {
    let disposed = false;
    async function follow() {
      const source = options.source();
      // An event that arrives before the list is newer than the list's entry for that item.
      const followed = new Set<ItemId>();
      await source.subscribe((event) => {
        followed.add(event.item);
        if (!disposed) receive(event);
      });
      const running = await source.running();
      if (!disposed) for (const event of running) if (!followed.has(event.item)) receive(event);
    }
    void follow().catch(options.onError);
    return () => {
      disposed = true;
    };
  });
  function start(item: ItemId, run: (source: DownloadsSource) => Promise<void>) {
    receive({ item, status: { state: "queued" } });
    run(options.source()).catch((error: unknown) =>
      receive({ item, status: { state: "failed", reason: "storage", detail: String(error) } }),
    );
  }
  return {
    items: () => Object.keys(states),
    status: (item: ItemId): DownloadStatusDto | undefined => states[item],
    save(item: ItemId, quality: QualityDto) {
      start(item, (source) => source.save(item, quality));
    },
    saveChat(item: ItemId) {
      start(item, (source) => source.saveChat(item));
    },
    cancel(item: ItemId) {
      options.source().cancel(item).catch(options.onError);
    },
    /** Drops the state of a save that became a recording, which reports on its own. */
    forget(item: ItemId) {
      setStates((draft) => {
        delete draft[item];
      });
    },
  };
}
