import { createEffect, createSignal, onCleanup } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { pauseWhenHidden } from "../player/hidden";
import { sound } from "../player/volume";
import { toastError } from "../ui/components/error-text";
import { soundAt, spansOf, type Span } from "./clock";
import type { Broadcast } from "./rows";
import type { MemorySource } from "./source";

/** Where the preview stands, on the item's clock. */
interface Place {
  broadcast: Broadcast;
  at: number;
}

/**
 * Plays the sound of one broadcast at a time, on the item's clock. Nothing loads until it plays.
 * `start` puts it at a new place. Another broadcast stops the sound, and so does no place at all.
 */
export function createPreviewPlayer(options: {
  source: () => Pick<MemorySource, "playable" | "mediaUrl">;
  start: () => Place | undefined;
}) {
  const { source, start } = options;
  const [broadcast, setBroadcast] = createSignal<Broadcast | undefined>(() => start()?.broadcast);
  const [seconds, setSeconds] = createSignal<number>(() => start()?.at ?? 0);
  const [playing, setPlaying] = createSignal(false);
  const audio = new Audio();
  /** What the handlers go by, since a signal lags the write before it. */
  let now: { item: ItemId; hasMedia: boolean; at: number; plays: boolean } | undefined;
  let spans: Span[] | undefined;
  let current = 0;
  /** Counts starts, so one that something newer overtook does nothing. */
  let turn = 0;

  createEffect(
    () => sound(),
    ({ volume, muted }) => {
      audio.volume = volume / 100;
      audio.muted = muted;
    },
  );

  function move(at: number) {
    if (now) now.at = at;
    setSeconds(at);
  }

  function pause() {
    turn++;
    if (now) now.plays = false;
    setPlaying(false);
    audio.pause();
  }

  function unload() {
    pause();
    spans = undefined;
    release();
  }

  function release() {
    audio.pause();
    audio.removeAttribute("src");
    audio.load();
  }

  function fail(error: unknown) {
    if (!now?.plays) return;
    unload();
    toastError("미리 듣기를 재생하지 못했어요.", error);
  }

  /** Sounds what is at the current position, or ends past the last stretch. */
  async function sounds(from: Span[], item: ItemId) {
    const found = soundAt(from, now?.at ?? 0);
    if (!found) return pause();
    current = found.index;
    move(Math.max(now?.at ?? 0, found.span.start));
    const url = source().mediaUrl(item, found.span.version);
    if (audio.getAttribute("src") !== url) audio.src = url;
    audio.currentTime = found.file;
    try {
      await audio.play();
    } catch (error) {
      // A pause or another file ends a play that still starts.
      if (!(error instanceof DOMException && error.name === "AbortError")) fail(error);
    }
  }

  async function play() {
    if (!now?.hasMedia) return;
    const { item } = now;
    const mine = ++turn;
    now.plays = true;
    setPlaying(true);
    try {
      const read = spans ?? spansOf(await source().playable(item));
      if (turn !== mine) return;
      spans = read;
      await sounds(read, item);
    } catch (error) {
      if (turn === mine) fail(error);
    }
  }

  /** Goes on with the next stretch, or ends. */
  function advance() {
    if (!now?.plays || !spans) return;
    const next = spans[current + 1];
    if (!next) {
      pause();
      move(0);
      return;
    }
    move(next.start);
    void sounds(spans, now.item);
  }

  audio.addEventListener("timeupdate", () => {
    const span = spans?.[current];
    if (!now?.plays || !span || audio.seeking) return;
    const at = span.start + audio.currentTime - span.at;
    if (at >= span.end) advance();
    else move(at);
  });
  audio.addEventListener("ended", advance);
  audio.addEventListener("error", () => fail(audio.error?.message ?? "unplayable"));
  // A cleanup must not write signals, so it only stops what still plays or starts.
  onCleanup(() => {
    turn++;
    now = undefined;
    release();
  });
  pauseWhenHidden(pause);

  function load({ broadcast: { item, hasMedia }, at }: Place) {
    if (now?.item === item) {
      now.at = at;
      if (now.plays) void play();
      return;
    }
    unload();
    now = { item, hasMedia, at, plays: false };
  }
  createEffect(
    () => start(),
    (place) => {
      if (place) {
        load(place);
        return;
      }
      unload();
      now = undefined;
    },
  );

  /** Moves within the broadcast, and plays on if it plays. */
  function seek(at: number) {
    move(at);
    if (now?.plays) void play();
  }

  return {
    broadcast,
    seconds,
    playing,
    seek,
    /** Puts the preview at another place until `start` changes. */
    cue(place: Place) {
      setBroadcast(place.broadcast);
      setSeconds(place.at);
      load(place);
    },
    /** Plays from `at`. Without a saved file it only moves there. */
    playFrom(at: number) {
      move(at);
      void play();
    },
    toggle() {
      if (now?.plays) pause();
      else void play();
    },
  };
}
