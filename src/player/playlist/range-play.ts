import { createEffect, createMemo, createSignal } from "solid-js";
import type { Range } from "../timeline/timeline";
import {
  afterRange,
  continueAt,
  finish,
  playlist,
  recheck,
  skip,
  stuck,
  type Filter,
  type Playlist,
} from "./playlist";

/** Right after a seek, reports may still come from before it for this long. */
const SETTLE_MS = 1_000;

/**
 * Starts the Watch play `turn` where its filter allows, keeps it inside the filter's ranges, and
 * moves on where they run out.
 */
export function createRangePlay(options: {
  turn: number;
  /** What `filter` plays of the item. `undefined` for all of it, or while still unknown. */
  ranges: (filter: Filter) => Range[] | undefined;
  /** Something else plays, such as a version alone, which the filter waits for. */
  apart: () => boolean;
  /** Where the item starts when nothing played it yet. */
  resume: () => number | undefined;
  /** Playback starts over at a place of its own. */
  onOpen: () => void;
  seek: (seconds: number) => void;
  pause: () => void;
}) {
  const { turn } = options;
  /** The list this play is part of, while Watch still plays it. */
  const state = createMemo((): Playlist | undefined => {
    const found = playlist();
    return found?.turn === turn ? found : undefined;
  });
  const filter = createMemo((): Filter => state()?.filter ?? "all");
  /** This occurrence failed or has nothing the filter plays, and nothing else could play. */
  const blocked = createMemo(() => {
    const found = state();
    return found && stuck(found);
  });
  /** Where the play starts, once its filter's ranges are known. */
  const [opening, setOpening] = createSignal<{ at: number | undefined }>();
  /** The same, for the effect that sets it. */
  let opened = false;
  /** Where `open` started playback, until a report says where it is. */
  let openedAt: number | undefined;
  /** Where the last report or a start the page asked for put playback. */
  let at: number | undefined;
  /** When a seek last moved playback, after which reports may still come from before it. */
  let soughtAt = -Infinity;
  /** The filter in place when a broadcast became the saved item, which plays whole until it changes. */
  let whole: Filter | undefined;
  /** The ranges playback follows, set once it follows a filter, for playback events. */
  let followed: Range[] | "all" | undefined;
  /** The filter `followed` is for. */
  let following: Filter | undefined;
  /** Playback stopped as the filter's ranges ran out, so another filter plays on from there. */
  let ranOut = false;

  function open(start: number | undefined) {
    opened = true;
    openedAt = start;
    options.onOpen();
    setOpening({ at: start });
  }

  /** Leaving the filter's last range moves to the next occurrence, or stops after the last. */
  function moveOn() {
    ranOut = true;
    options.pause();
    finish(turn);
  }

  // Starts the play inside the filter's ranges, and follows a filter changed while it plays.
  createEffect(
    () => ({
      shown: filter(),
      found: options.ranges(filter()),
      stopped: blocked() !== undefined,
      apart: options.apart(),
      restart: state()?.restart ?? false,
      resume: options.resume(),
    }),
    ({ shown, found, stopped, apart, restart, resume }) => {
      if (apart || shown === whole) return;
      whole = undefined;
      if (stopped) {
        // Opens again where it was once a filter finds something to play.
        followed = following = undefined;
        opened = false;
        openedAt = undefined;
        setOpening(undefined);
        return;
      }
      if (shown === "all") {
        followed = following = shown;
        if (!opened) open(at ?? (restart ? 0 : resume));
        else if (ranOut && at !== undefined) options.seek(at);
        return;
      }
      if (!found) return;
      const changed = following !== shown;
      if (found.length === 0) {
        // An edit that takes the last range away leaves playback where it is.
        if (opened && !changed) followed = found;
        // A change of filter never leaves a video that already plays.
        else skip(turn, "empty", opened);
        return;
      }
      followed = found;
      following = shown;
      const from = at ?? openedAt ?? (restart ? 0 : (resume ?? 0));
      if (!opened) {
        open(continueAt(found, from) ?? found[0].start);
        return;
      }
      // An edit that moves a range leaves playback where it is until it runs out.
      if (!changed) return;
      // Past the last range, the filter starts the video's ranges over.
      const next = continueAt(found, from) ?? found[0].start;
      if (next !== from || ranOut) options.seek(next);
    },
  );

  return {
    state,
    filter,
    blocked,
    opening,
    /** The page starts the item at `seconds` itself, as after a version that played alone. */
    startAt(seconds: number) {
      at = seconds;
    },
    /** The same, for other media of an item that may have failed before. */
    retryAt(seconds: number) {
      at = seconds;
      recheck(turn);
    },
    /** The saved item takes over from a broadcast at `seconds`, and plays whole for now. */
    takeOver(seconds: number) {
      at = seconds;
      opened = true;
      whole = filter();
      recheck(turn);
      setOpening({ at: seconds });
    },
    /** Playback reported `seconds`. Moves on where it ran out of one of the filter's ranges. */
    moved(seconds: number, sought: boolean) {
      const before = at;
      at = seconds;
      if (sought) {
        soughtAt = performance.now();
        ranOut = false;
        return;
      }
      if (before === undefined || followed === undefined || followed === "all") return;
      const next = afterRange(followed, before, seconds, performance.now() - soughtAt < SETTLE_MS);
      if (next === "end") moveOn();
      else if (next !== undefined) options.seek(next);
    },
  };
}
