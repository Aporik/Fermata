import { createStore, onSettled } from "solid-js";
import type {
  DownloadEventDto,
  DownloadStatusDto,
  ItemId,
  PromotionDto,
  QualityDto,
} from "../desktop/bindings";
import type { OpenPromotion } from "./describe";
import type { DownloadsSource } from "./source";

export type Downloads = ReturnType<typeof createDownloads>;

type Job = Pick<DownloadEventDto, "item" | "chat">;

/**
 * Follows every save and every chat replay job, apart, since a chat job runs after its save
 * ended. A running or failed job keeps its last state until the next one. Also follows the
 * promotions that save an ended broadcast's replay.
 */
export function createDownloads(options: {
  source: () => DownloadsSource;
  onSaved: (item: ItemId) => void;
  /** Runs as the person asks for a save. */
  onAsked: (item: ItemId) => void;
  onError: (error: unknown) => void;
}) {
  const [saves, setSaves] = createStore<Record<ItemId, DownloadStatusDto>>({});
  const [chats, setChats] = createStore<Record<ItemId, DownloadStatusDto>>({});
  const [promotions, setPromotions] = createStore<Record<ItemId, OpenPromotion>>({});
  const timers = new Map<string, number>();
  const key = (job: Job) => (job.chat ? "chat:" : "save:") + job.item;
  let pending: Promise<DownloadEventDto[]> | undefined;
  async function recheck(job: Job, timer: number) {
    // Several jobs may share a deadline that another request has since extended.
    pending ??= options
      .source()
      .running()
      .finally(() => {
        pending = undefined;
      });
    const running = await pending;
    if (timers.get(key(job)) !== timer) return;
    timers.delete(key(job));
    const event = running.find((entry) => entry.item === job.item && entry.chat === job.chat);
    if (event?.status.state === "retrying" && event.status.at) receive(event);
  }
  function clearRetry(job: Job) {
    const timer = timers.get(key(job));
    if (timer === undefined) return;
    window.clearTimeout(timer);
    timers.delete(key(job));
  }
  function receive(event: DownloadEventDto) {
    const { status } = event;
    const setStates = event.chat ? setChats : setSaves;
    clearRetry(event);
    // Another job can keep the runner busy past this retry's deadline.
    if (status.state === "retrying" && status.at) {
      const at = Date.parse(status.at);
      function expire() {
        const remaining = at - Date.now();
        if (remaining > 0) {
          // A scheduled broadcast can be farther away than a browser timeout allows.
          timers.set(key(event), window.setTimeout(expire, Math.min(remaining, 2_147_483_647)));
          return;
        }
        const timer = timers.get(key(event));
        if (timer === undefined) return;
        setStates((draft) => {
          const current = draft[event.item];
          if (current?.state === "retrying") current.at = null;
        });
        void recheck(event, timer).catch(options.onError);
      }
      if (at > Date.now()) expire();
    }
    setStates((draft) => {
      if (status.state === "done" || status.state === "cancelled") delete draft[event.item];
      else draft[event.item] = status;
    });
    if (status.state === "done") options.onSaved(event.item);
  }
  function receivePromotion({ item, state }: PromotionDto) {
    const before = promotions[item];
    setPromotions((draft) => {
      if (state.state === "idle") delete draft[item];
      else draft[item] = state;
    });
    // One that waits again has brought nothing yet.
    if (state.state === "idle" && before && before.state !== "waiting") options.onSaved(item);
  }
  onSettled(() => {
    let disposed = false;
    async function followPromotions() {
      const source = options.source();
      // An event that arrives before the list is newer than the list's entry for that item.
      const followed = new Set<ItemId>();
      await source.subscribePromotions((event) => {
        followed.add(event.item);
        if (!disposed) receivePromotion(event);
      });
      const open = await source.promotions();
      if (!disposed)
        for (const event of open) if (!followed.has(event.item)) receivePromotion(event);
    }
    void followPromotions().catch(options.onError);
    async function follow() {
      const source = options.source();
      // An event that arrives before the list is newer than the list's entry for that job.
      const followed = new Set<string>();
      await source.subscribe((event) => {
        followed.add(key(event));
        if (!disposed) receive(event);
      });
      const running = await source.running();
      if (!disposed) for (const event of running) if (!followed.has(key(event))) receive(event);
    }
    void follow().catch(options.onError);
    return () => {
      disposed = true;
      for (const timer of timers.values()) window.clearTimeout(timer);
      timers.clear();
    };
  });
  function start(job: Job, run: (source: DownloadsSource) => Promise<void>) {
    receive({ ...job, status: { state: "queued" } });
    run(options.source()).catch((error: unknown) =>
      receive({ ...job, status: { state: "failed", reason: "storage", detail: String(error) } }),
    );
  }
  return {
    /** Items with a save or a promotion. */
    items: () => [...new Set([...Object.keys(saves), ...Object.keys(promotions)])],
    /** Items with a chat replay job. */
    chatItems: () => Object.keys(chats),
    status: (item: ItemId): DownloadStatusDto | undefined => saves[item],
    promotion: (item: ItemId): OpenPromotion | undefined => promotions[item],
    chat: (item: ItemId): DownloadStatusDto | undefined => chats[item],
    save(item: ItemId, quality: QualityDto) {
      start({ item, chat: false }, (source) => source.save(item, quality));
      options.onAsked(item);
    },
    saveChat(item: ItemId) {
      start({ item, chat: true }, (source) => source.saveChat(item));
    },
    /** Stops the item's save and its chat replay. */
    cancel(item: ItemId) {
      options.source().cancel(item).catch(options.onError);
    },
    /** Stops only the chat replay. The saved media stays. */
    cancelChat(item: ItemId) {
      options.source().cancelChat(item).catch(options.onError);
    },
    /**
     * Shows the save that waits after a recording of `item` ended without capturing it, and then
     * runs `onWaiting`.
     */
    resume(item: ItemId, onWaiting: () => void) {
      async function read() {
        const running = await options.source().running();
        const save = running.find((event) => event.item === item && !event.chat);
        // A state that arrived meanwhile is newer.
        if (save && !saves[item]) receive(save);
        if (save) onWaiting();
      }
      read().catch(options.onError);
    },
    /** Drops the state of a save that a recording took over, which reports on its own. */
    forget(item: ItemId) {
      clearRetry({ item, chat: false });
      setSaves((draft) => {
        delete draft[item];
      });
    },
  };
}
