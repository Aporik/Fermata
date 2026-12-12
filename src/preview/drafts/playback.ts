import { createEffect, createSignal } from "solid-js";
import type { Song } from "./watch-fixtures";

export type Range = "all" | "songs" | "talk";

export type Playback = ReturnType<typeof createPlayback>;

export const slowest = 25;
export const fastest = 300;

/** A clock that plays, pauses and seeks like a video. It skips what `range` leaves out. */
export function createPlayback(
  duration: number,
  start: number,
  songs: Song[],
  options: {
    playing?: boolean;
    /** Runs at the end. Returns `true` to play again from the start. */
    onEnd?: () => boolean;
  } = {},
) {
  const [position, setPosition] = createSignal(start);
  const [playing, setPlaying] = createSignal(options.playing ?? false);
  const [range, setRange] = createSignal<Range>("all");
  /** In percent. */
  const [speed, setSpeed] = createSignal(100);

  function allowed(seconds: number) {
    if (range() === "all") return seconds;
    const song = songs.find(({ start, end }) => seconds >= start && seconds < end);
    if (range() === "talk") return song ? song.end : seconds;
    return song ? seconds : (songs.find(({ start }) => start > seconds)?.start ?? duration);
  }

  createEffect(playing, (on) => {
    if (!on) return;
    const timer = setInterval(() => {
      const next = Math.min(allowed(position() + (0.25 * speed()) / 100), duration);
      if (next < duration) setPosition(next);
      else if (options.onEnd?.()) setPosition(0);
      else {
        setPosition(duration);
        setPlaying(false);
      }
    }, 250);
    return () => clearInterval(timer);
  });

  return {
    duration,
    position,
    playing,
    range,
    setRange,
    speed,
    setSpeed: (percent: number) => void setSpeed(Math.min(Math.max(percent, slowest), fastest)),
    seek: (seconds: number) => void setPosition(Math.min(Math.max(seconds, 0), duration)),
    toggle: () => void setPlaying(!playing()),
  };
}
