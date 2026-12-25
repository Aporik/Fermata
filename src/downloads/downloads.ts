import { createSignal, createStore, onSettled } from "solid-js";
import type {
  DownloadEventDto,
  DownloadStatusDto,
  ItemId,
  PromotionDto,
  QualityDto,
} from "../desktop/bindings";
import type { OpenPromotion } from "./describe";
import { isOver, remember, type Ended } from "./ended";
import type { DownloadsSource } from "./source";
import { isPromoting } from "./step";

export type Downloads = ReturnType<typeof createDownloads>;

type Job = Pick<DownloadEventDto, "item" | "chat">;

/** Whether the work that was open when the window started following is known. */
export type Listed = "reading" | "read" | "failed";

/** Runs `follow` until it succeeds, and never again after. */
export function once(follow: () => Promise<void>) {
  let following: Promise<void> | undefined;
  return () =>
    (following ??= follow().catch((error: unknown) => {
      following = undefined;
      throw error;
    }));
}

/**
 * Follows every save and every chat replay job, apart, since a chat job runs after its save
 * ended. A running or failed job keeps its last state until the next one, and the last ones that
 * finished or were cancelled stay until Fermata quits. Also follows the promotions that save an
 * ended broadcast's replay.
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
  const [ended, setEnded] = createSignal<readonly Ended[]>([]);
  const [listed, setListed] = createSignal<Listed>("reading");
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
    if (isOver(status)) end(event, status);
    else forgetEnd(event);
    setStates((draft) => {
      if (["done", "cancelled", "dropped"].includes(status.state)) delete draft[event.item];
      else draft[event.item] = status;
    });
    if (status.state === "done") options.onSaved(event.item);
  }
  function end({ item, chat }: Job, status: Ended["status"]) {
    setEnded((list) => remember(list, { item, chat, status, at: Date.now() }));
  }
  function forgetEnd({ item, chat }: Job) {
    const same = (entry: Ended) => entry.item === item && entry.chat === chat;
    setEnded((list) => (list.some(same) ? list.filter((entry) => !same(entry)) : list));
  }
  function receivePromotion({ item, state }: PromotionDto) {
    const before = promotions[item];
    // A watch page read tells a wait again. Keeping it lets a row cleared from the list stay cleared.
    if (before && sameWait(before, state)) return;
    setPromotions((draft) => {
      if (state.state === "idle") delete draft[item];
      else draft[item] = state;
    });
    // Every version that is saved is applied last, so one that failed never gets there.
    if (before?.state === "applying" && state.state !== "applying")
      end({ item, chat: false }, { state: "done" });
    // One that waits again, or whose replay failed, has brought nothing yet.
    if (state.state === "idle" && before && isPromoting(before)) options.onSaved(item);
  }
  let disposed = false;
  /** What events told of, which is newer than a list that is read later. */
  const told = new Set<string>();
  const promotionKey = (item: ItemId) => "promotion:" + item;
  const follow = once(() =>
    options.source().subscribe((event) => {
      told.add(key(event));
      if (!disposed) receive(event);
    }),
  );
  const followPromotions = once(() =>
    options.source().subscribePromotions((event) => {
      told.add(promotionKey(event.item));
      if (!disposed) receivePromotion(event);
    }),
  );
  async function list() {
    try {
      const source = options.source();
      await Promise.all([follow(), followPromotions()]);
      await Promise.all([
        source.running().then((running) => {
          for (const event of running) if (!disposed && !told.has(key(event))) receive(event);
        }),
        source.promotions().then((open) => {
          for (const event of open)
            if (!disposed && !told.has(promotionKey(event.item))) receivePromotion(event);
        }),
      ]);
      setListed("read");
    } catch (error) {
      if (listed() === "reading") options.onError(error);
      setListed("failed");
    }
  }
  onSettled(() => {
    void list();
    return () => {
      disposed = true;
      for (const timer of timers.values()) window.clearTimeout(timer);
      timers.clear();
    };
  });
  function start(
    job: Job,
    quality: QualityDto | null,
    run: (source: DownloadsSource) => Promise<void>,
  ) {
    receive({ ...job, status: { state: "queued" } });
    run(options.source()).catch((error: unknown) => {
      const detail = String(error);
      receive({ ...job, status: { state: "failed", reason: "storage", detail, quality } });
    });
  }
  return {
    /** Items with a save or a promotion. */
    items: () => [...new Set([...Object.keys(saves), ...Object.keys(promotions)])],
    /** Items with a chat replay job. */
    chatItems: () => Object.keys(chats),
    status: (item: ItemId): DownloadStatusDto | undefined => saves[item],
    promotion: (item: ItemId): OpenPromotion | undefined => promotions[item],
    chat: (item: ItemId): DownloadStatusDto | undefined => chats[item],
    /** The saves and chat replays that finished or were cancelled, the latest first. */
    ended,
    listed,
    /** Follows and reads the open work again after that failed. */
    list,
    save(item: ItemId, quality: QualityDto) {
      start({ item, chat: false }, quality, (source) => source.save(item, quality));
      options.onAsked(item);
    },
    saveChat(item: ItemId) {
      start({ item, chat: true }, null, (source) => source.saveChat(item));
    },
    /** Stops the item's save and its chat replay. */
    cancel(item: ItemId) {
      options.source().cancel(item).catch(options.onError);
    },
    /** Stops only the chat replay. The saved media stays. */
    cancelChat(item: ItemId) {
      options.source().cancelChat(item).catch(options.onError);
    },
    /** Clears the end of a save or a chat replay. */
    forgetEnd,
    /** Notes that the recording of `item` ended and left versions. */
    recorded(item: ItemId) {
      end({ item, chat: false }, { state: "done" });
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

/** Whether `state` is the wait that `before` already is. */
function sameWait(before: OpenPromotion, state: PromotionDto["state"]) {
  if (state.state === "waiting") return before.state === "waiting";
  return (
    state.state === "replayFailed" &&
    before.state === "replayFailed" &&
    before.error === state.error
  );
}
