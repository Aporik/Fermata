import { createMemo, createSignal, createStore, onSettled } from "solid-js";
import type {
  ItemId,
  PromotionDto,
  RecordingDto,
  RecordingStateDto,
  VersionId,
} from "../desktop/bindings";
import { reviewChecks } from "./describe";
import type { LiveSource } from "./source";

export type Live = ReturnType<typeof createLive>;

/** Promotion runs in the background without events, so its list is read again this often. */
const PROMOTIONS_EVERY_MS = 60_000;

/**
 * Follows recordings and live items' promotion. An open recording keeps its last state. One that
 * ended well or was cancelled is dropped, and one that missed or broke stays until the next.
 */
export function createLive(options: {
  source: () => LiveSource;
  /** A recording started for `item`, so a save that queued it no longer waits. */
  onRecording: (item: ItemId) => void;
  /** A recording of `item` ended, so the item may have new versions. */
  onEnded: (item: ItemId) => void;
  onError: (error: unknown) => void;
}) {
  const [recordings, setRecordings] = createStore<Record<ItemId, RecordingStateDto>>({});
  const [promotions, setPromotions] = createSignal<PromotionDto[]>([]);
  // Each showing is a new request, so the dialog reads the item again. The request stays while
  // the dialog closes, so its content does not change as it leaves.
  const [shown, setShown] = createSignal<{ item: ItemId }>();
  const [open, setOpen] = createSignal(false);
  const byItem = createMemo(
    () => new Map(promotions().map((promotion) => [promotion.item, promotion])),
  );
  const review = createMemo(() =>
    promotions().flatMap((promotion) =>
      reviewChecks(promotion).map((check) => ({ promotion, check })),
    ),
  );
  let reading = 0;
  async function reload() {
    const read = ++reading;
    const list = await options.source().promotions();
    // A slower earlier read never replaces a newer one.
    if (read === reading) setPromotions(list);
  }
  function receive(event: RecordingDto) {
    const { item, state } = event;
    const kept =
      state.state === "missed" ||
      (state.state === "ended" && (state.ended === "failed" || state.unfinalized > 0)) ||
      state.state === "waiting" ||
      state.state === "recording" ||
      state.state === "finalizing";
    setRecordings((draft) => {
      if (kept) draft[item] = state;
      else delete draft[item];
    });
    options.onRecording(item);
    if (state.state === "ended" || state.state === "missed") {
      options.onEnded(item);
      void reload().catch(options.onError);
    }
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
      const open = await source.recordings();
      if (!disposed) for (const event of open) if (!followed.has(event.item)) receive(event);
    }
    void follow().catch(options.onError);
    void reload().catch(options.onError);
    const timer = window.setInterval(
      () => void reload().catch(options.onError),
      PROMOTIONS_EVERY_MS,
    );
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  });
  return {
    recording: (item: ItemId): RecordingStateDto | undefined => recordings[item],
    promotion: (item: ItemId): PromotionDto | undefined => byItem().get(item),
    /** Comparisons that could not tell, with both versions kept whole. Nothing waits on them. */
    review,
    reload() {
      void reload().catch(options.onError);
    },
    /** The item whose versions the dialog shows. */
    shown,
    open,
    show(item: ItemId) {
      setShown({ item });
      setOpen(true);
    },
    hide() {
      setOpen(false);
    },
    async settle(item: ItemId) {
      await options.source().settle(item);
      await reload();
    },
    /** Opens one version in the default player. */
    play(item: ItemId, version: VersionId) {
      return options.source().openVersion(item, version);
    },
  };
}
