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
  const timers = new Map<ItemId, number>();
  let pending: Promise<DownloadEventDto[]> | undefined;
  async function recheck(item: ItemId, timer: number) {
    // Several saves may share a deadline that another request has since extended.
    pending ??= options
      .source()
      .running()
      .finally(() => {
        pending = undefined;
      });
    const running = await pending;
    if (timers.get(item) !== timer) return;
    timers.delete(item);
    const event = running.find((entry) => entry.item === item);
    if (event?.status.state === "retrying" && event.status.at) receive(event);
  }
  function clearRetry(item: ItemId) {
    const timer = timers.get(item);
    if (timer === undefined) return;
    window.clearTimeout(timer);
    timers.delete(item);
  }
  function receive(event: DownloadEventDto) {
    const { item, status } = event;
    clearRetry(item);
    // Another save can keep the runner busy past this retry's deadline.
    if (status.state === "retrying" && status.at) {
      const at = Date.parse(status.at);
      function expire() {
        const remaining = at - Date.now();
        if (remaining > 0) {
          // A scheduled broadcast can be farther away than a browser timeout allows.
          timers.set(item, window.setTimeout(expire, Math.min(remaining, 2_147_483_647)));
          return;
        }
        const timer = timers.get(item);
        if (timer === undefined) return;
        setStates((draft) => {
          const current = draft[item];
          if (current?.state === "retrying") current.at = null;
        });
        void recheck(item, timer).catch(options.onError);
      }
      if (at > Date.now()) expire();
    }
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
      for (const item of timers.keys()) clearRetry(item);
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
      clearRetry(item);
      setStates((draft) => {
        delete draft[item];
      });
    },
  };
}
