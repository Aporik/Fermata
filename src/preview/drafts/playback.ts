import { createEffect, createSignal } from "solid-js";
import type { Song } from "./watch-fixtures";

export type Range = "all" | "songs" | "talk";

export type Playback = ReturnType<typeof createPlayback>;

/** A clock that plays, pauses and seeks like a video. It skips what `range` leaves out. */
export function createPlayback(duration: number, start: number, songs: Song[]) {
  const [position, setPosition] = createSignal(start);
  const [playing, setPlaying] = createSignal(false);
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
      setPosition(next);
      if (next === duration) setPlaying(false);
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
    setSpeed,
    seek: (seconds: number) => void setPosition(seconds),
    toggle: () => void setPlaying(!playing()),
  };
}
