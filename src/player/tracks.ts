import type { Heard, RowKey, Song, Track as TrackDto } from "../desktop/bindings";

/** A song's stretch of the player's bar, by start. */
export interface Track {
  /** The setlist row, or `null` for singing no row names. */
  row: RowKey | null;
  title: string;
  start: number;
  end: number;
  /** Neither the list nor the audio gave the end. */
  estimated: boolean;
  /** For a track no row names, the singing it plays. */
  audio: Heard | null;
}

/** A seek can land this far short of a start and still be at it. */
const SLACK = 0.001;
/** From this far into a track, Previous restarts it. */
const RESTART = 3;

export function tracksOf(found: TrackDto[]): Track[] {
  return found
    .flatMap(({ start, end, ...track }) =>
      start !== null && end !== null && start < end ? [{ ...track, start, end }] : [],
    )
    .sort((a, b) => a.start - b.start);
}

/** The track that plays at `seconds`: of those not yet over, the one that started last. */
export function playingAt(tracks: Track[], seconds: number): Track | undefined {
  return tracks.findLast((track) => track.start - SLACK <= seconds && seconds < track.end);
}

/** Where Next goes from `seconds`. */
export function nextStart(tracks: Track[], seconds: number): number | undefined {
  return tracks.find((track) => track.start > seconds + SLACK)?.start;
}

/**
 * Where Previous goes from `seconds`: the playing track's start from 3 seconds into it, else the
 * start before, which in a gap is the last one passed.
 */
export function previousStart(tracks: Track[], seconds: number): number | undefined {
  const playing = playingAt(tracks, seconds);
  if (playing && seconds - playing.start >= RESTART) return playing.start;
  const from = playing?.start ?? seconds;
  return tracks.findLast((track) => track.start < from - SLACK)?.start ?? playing?.start;
}

/** A row's key as text, to compare and key rows by. */
export function rowKey(key: RowKey): string {
  switch (key.kind) {
    case "line":
      return `line:${key.snapshot}:${key.line}`;
    case "authored":
      return `authored:${key.id}`;
  }
}

/** A track's identity in its item and clock: its row, else the singing it plays. */
export function trackKey(track: Pick<Track, "row" | "audio" | "start">): string {
  if (track.row) return rowKey(track.row);
  const start = track.audio?.start ?? track.start;
  return `audio:${track.audio?.version ?? "remote"}:${Math.round(start * 1000)}`;
}

/** The artists of a row's songs, or `null` when none is known. */
export function artistsOf(songs: Song[]): string | null {
  const names = [...new Set(songs.flatMap((song) => (song.artist ? [song.artist] : [])))];
  return names.length > 0 ? names.join(", ") : null;
}
