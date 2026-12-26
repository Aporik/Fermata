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

/** A playable chapter stretch on the bar, bounded by tracks and gaps. */
export interface Chapter {
  start: number;
  end: number;
}

/** A seek can land this far short of a start and still be at it. */
const SLACK = 0.001;
/** From this far into a chapter, Previous restarts it. */
const RESTART = 3;
/** Stretches shorter than a second between tracks or beside an edge are not split out as chapters. */
const SEAM = 1;

export function tracksOf(found: TrackDto[]): Track[] {
  return found
    .flatMap(({ start, end, ...track }) =>
      start !== null && end !== null && start < end ? [{ ...track, start, end }] : [],
    )
    .sort((a, b) => a.start - b.start);
}

/**
 * Playable chapter stretches across `bar`, cut at each track's start and end and broken across
 * `gaps`. Tiny seams under a second do not split into separate chapters.
 */
export function chaptersOf(
  bar: Chapter,
  tracks: readonly Pick<Track, "start" | "end">[],
  gaps: readonly Chapter[] = [],
): Chapter[] {
  if (bar.end <= bar.start) return [];
  const mergedGaps: Chapter[] = [];
  for (const gap of [...gaps].sort((a, b) => a.start - b.start)) {
    const start = Math.max(gap.start, bar.start);
    const end = Math.min(gap.end, bar.end);
    if (start >= end) continue;
    const prev = mergedGaps.at(-1);
    if (prev && start <= prev.end) prev.end = Math.max(prev.end, end);
    else mergedGaps.push({ start, end });
  }

  const spans: Chapter[] = [];
  let cursor = bar.start;
  for (const gap of mergedGaps) {
    if (gap.start > cursor) spans.push({ start: cursor, end: gap.start });
    cursor = Math.max(cursor, gap.end);
  }
  if (bar.end > cursor) spans.push({ start: cursor, end: bar.end });

  const clamped = tracks
    .flatMap((track) => {
      const start = Math.max(track.start, bar.start);
      const end = Math.min(track.end, bar.end);
      return start < end ? [{ start, end }] : [];
    })
    .sort((a, b) => a.start - b.start);

  const chapters: Chapter[] = [];
  for (const span of spans) {
    const rawCuts: number[] = [];
    for (const track of clamped) {
      if (track.start > span.start + SEAM && track.start < span.end - SEAM)
        rawCuts.push(track.start);
      const coveredAfter = clamped.some(
        (other) => other !== track && other.start - SEAM < track.end && track.end < other.end,
      );
      if (!coveredAfter && track.end > span.start + SEAM && track.end < span.end - SEAM)
        rawCuts.push(track.end);
    }
    rawCuts.sort((a, b) => a - b);

    let from = span.start;
    for (const cut of rawCuts) {
      if (cut - from < SEAM || span.end - cut < SEAM) continue;
      chapters.push({ start: from, end: cut });
      from = cut;
    }
    chapters.push({ start: from, end: span.end });
  }
  return chapters;
}

/** The track that plays at `seconds`: of those not yet over, the one that started last. */
export function playingAt(tracks: Track[], seconds: number): Track | undefined {
  return tracks.findLast((track) => track.start - SLACK <= seconds && seconds < track.end);
}

/** Where Next goes from `seconds`: the next chapter's start. */
export function nextStart(
  chapters: readonly Pick<Chapter, "start">[],
  seconds: number,
): number | undefined {
  return chapters.find((chapter) => chapter.start > seconds + SLACK)?.start;
}

/**
 * Where Previous goes from `seconds`: the current chapter's start from 3 seconds into it, else the
 * chapter before, which in a gap is the last one passed.
 */
export function previousStart(chapters: readonly Chapter[], seconds: number): number | undefined {
  const current = chapters.findLast(
    (chapter) => chapter.start - SLACK <= seconds && seconds < chapter.end,
  );
  if (current && seconds - current.start >= RESTART) return current.start;
  const from = current?.start ?? seconds;
  return chapters.findLast((chapter) => chapter.start < from - SLACK)?.start;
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
