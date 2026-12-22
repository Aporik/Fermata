import { createSignal, createStore, onSettled } from "solid-js";
import type { BarDto, ItemId, RecordingDto, RecordingStateDto } from "../desktop/bindings";
import type { Listed } from "../downloads/downloads";
import { isOpen } from "./describe";
import type { LiveSource } from "./source";

export type Live = ReturnType<typeof createLive>;

/** A promotion can settle or drop a version without an event, so the bars are read again this often. */
const TIMELINES_EVERY_MS = 60_000;

/**
 * Follows recordings and live items' versions on broadcast time. An open recording keeps its last state. One that
 * ended well or was cancelled is dropped, and one that missed or broke stays until the next.
 */
export function createLive(options: {
  source: () => LiveSource;
  /** A recording started for `item`, so a save that queued it no longer waits. */
  onRecording: (item: ItemId) => void;
  /**
   * The recording of `item` was planned, was cancelled, or began capturing, from when the item
   * goes by its broadcast's start.
   */
  onPlanned: (item: ItemId) => void;
  /** A recording of `item` ended, so the item may have new versions. `saved` when all of it is. */
  onEnded: (item: ItemId, saved: boolean) => void;
  onError: (error: unknown) => void;
}) {
  const [recordings, setRecordings] = createStore<Record<ItemId, RecordingStateDto>>({});
  const [listed, setListed] = createSignal<Listed>("reading");
  const [timelines, setTimelines] = createSignal<Map<ItemId, BarDto>>(new Map());
  let reading = 0;
  async function reload() {
    const read = ++reading;
    const list = await options.source().timelines();
    // A slower earlier read never replaces a newer one.
    if (read === reading) setTimelines(new Map(list.map((entry) => [entry.item, entry.bar])));
  }
  /** `listed` marks a state read with the open recordings at launch, not a change. */
  function receive(event: RecordingDto, { listed }: { listed: boolean }) {
    const { item, state } = event;
    const kept =
      state.state === "missed" ||
      (state.state === "ended" && (state.ended === "failed" || state.unfinalized > 0)) ||
      isOpen(state);
    const known = recordings[item];
    const planned =
      isOpen(state) !== isOpen(known) ||
      (state.state === "recording" && known?.state !== "recording");
    setRecordings((draft) => {
      if (kept) draft[item] = state;
      else delete draft[item];
    });
    options.onRecording(item);
    if (state.state === "ended" || state.state === "missed") {
      options.onEnded(item, state.state === "ended" && !kept && state.versions > 0);
      void reload().catch(options.onError);
    } else if (planned && !listed) options.onPlanned(item);
  }
  let disposed = false;
  /** Items that an event told of, which is newer than a list that is read later. */
  const told = new Set<ItemId>();
  async function list() {
    try {
      const open = await options.source().recordings();
      if (disposed) return;
      for (const event of open) if (!told.has(event.item)) receive(event, { listed: true });
      setListed("read");
    } catch (error) {
      if (listed() === "reading") options.onError(error);
      setListed("failed");
    }
  }
  onSettled(() => {
    async function follow() {
      await options.source().subscribe((event) => {
        told.add(event.item);
        if (!disposed) receive(event, { listed: false });
      });
      await list();
    }
    follow().catch((error: unknown) => {
      options.onError(error);
      setListed("failed");
    });
    void reload().catch(options.onError);
    const timer = window.setInterval(
      () => void reload().catch(options.onError),
      TIMELINES_EVERY_MS,
    );
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  });
  return {
    /** Items whose stream is being recorded or waits to be. */
    open: () => Object.keys(recordings).filter((item) => isOpen(recordings[item])),
    /** Items whose recording is open, missed its stream or broke. */
    items: () => Object.keys(recordings),
    listed,
    /** Reads the open recordings again after that failed. */
    list,
    recording: (item: ItemId): RecordingStateDto | undefined => recordings[item],
    timeline: (item: ItemId): BarDto | undefined => timelines().get(item),
    /**
     * Drops a missed or broken recording of `item`, whose replay a save waits for or has brought.
     * Parts that could not become versions still show.
     */
    leaveToSave(item: ItemId) {
      setRecordings((draft) => {
        const state = draft[item];
        if (state?.state === "missed" || (state?.state === "ended" && !state.unfinalized))
          delete draft[item];
      });
    },
    /** Clears a missed or broken recording of `item`. */
    dismiss(item: ItemId) {
      setRecordings((draft) => {
        if (!isOpen(draft[item])) delete draft[item];
      });
    },
    reload() {
      void reload().catch(options.onError);
    },
  };
}
