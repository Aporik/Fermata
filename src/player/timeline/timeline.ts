import type { Range as RangeDto } from "../../desktop/bindings";
import type { Row as SongRow } from "../setlists/setlists";
import { playingAt, rowKey, trackKey, type Track } from "../tracks";

/** A stretch of the bar, start inclusive and end exclusive. */
interface Range {
  start: number;
  end: number;
}

export function boundedRanges(found: RangeDto[]): Range[] {
  return found.flatMap(({ start, end }) =>
    start !== null && end !== null && start < end ? [{ start, end }] : [],
  );
}

/** What `타임라인` shows. Playback never follows it. */
export type Filter = "all" | "songs" | "talk";

/** One line of the timeline, by start on the player's bar. */
export type Entry =
  | {
      kind: "song";
      key: string;
      /** Where a click seeks, when the bar holds it. */
      at: number | undefined;
      /** The setlist row, or `null` for singing no row names. */
      row: SongRow | null;
      track: Track | undefined;
    }
  /** Analysed sound without singing. */
  | { kind: "quiet"; key: string; start: number; end: number };

/** Analysed stretches shorter than this are left out. */
const QUIET_SECONDS = 1;

export function timeline(input: {
  /** The shown setlist's rows by start, removed ones only while editing. */
  songs: SongRow[];
  tracks: Track[];
  /** Where analysis heard the bar. */
  analyzed: Range[];
}): Entry[] {
  const byRow = new Map<string, Track>();
  for (const track of input.tracks) {
    const key = track.row && rowKey(track.row);
    if (key && !byRow.has(key)) byRow.set(key, track);
  }
  const placed: { order: number; entry: Entry }[] = [];
  for (const row of input.songs) {
    const track = byRow.get(rowKey(row.key));
    const at = row.start?.at ?? track?.start;
    placed.push({
      order: at ?? row.start?.seconds ?? Infinity,
      entry: { kind: "song", key: songKey(row), at, row, track },
    });
  }
  for (const track of input.tracks) {
    if (track.row) continue;
    placed.push({
      order: track.start,
      entry: { kind: "song", key: `track:${trackKey(track)}`, at: track.start, row: null, track },
    });
  }
  for (const range of without(input.analyzed, input.tracks)) {
    if (range.end - range.start < QUIET_SECONDS) continue;
    placed.push({
      order: range.start,
      entry: {
        kind: "quiet",
        key: `quiet:${Math.round(range.start * 1000)}`,
        start: range.start,
        end: range.end,
      },
    });
  }
  // Songs come first at a shared start, since they take the highlight.
  const rank = (entry: Entry) => (entry.kind === "song" ? 0 : 1);
  return placed
    .sort((a, b) => a.order - b.order || rank(a.entry) - rank(b.entry))
    .map(({ entry }) => entry);
}

function songKey(row: SongRow) {
  return `song:${rowKey(row.key)}`;
}

/**
 * The index in `before` of each entry of `after`. Copying a collected list for its first own song
 * gives every row a new key, so songs also match by their time and titles.
 */
export function sameEntries(before: Entry[], after: Entry[]): (number | undefined)[] {
  const byKey = new Map(before.map((entry, index) => [entry.key, index]));
  const found = after.map((entry) => byKey.get(entry.key));
  const taken = new Set(found);
  return found.map((known, index) => {
    const text = songText(after[index]);
    if (known !== undefined || text === undefined) return known;
    const copied = before.findIndex((entry, at) => !taken.has(at) && songText(entry) === text);
    if (copied < 0) return undefined;
    taken.add(copied);
    return copied;
  });
}

function songText(entry: Entry | undefined) {
  if (entry?.kind !== "song" || !entry.row) return undefined;
  return JSON.stringify([entry.row.start?.seconds, entry.row.songs.map((song) => song.title)]);
}

/** The entries a filter keeps. */
export function filtered(entries: Entry[], filter: Filter): Entry[] {
  if (filter === "all") return entries;
  return entries.filter((entry) => (entry.kind === "song") === (filter === "songs"));
}

/** The entry that plays at `seconds`. */
export function playingEntry(
  entries: Entry[],
  tracks: Track[],
  seconds: number,
): string | undefined {
  const track = playingAt(tracks, seconds);
  if (track) {
    const key = track.row ? `song:${rowKey(track.row)}` : `track:${trackKey(track)}`;
    if (entries.some((entry) => entry.key === key)) return key;
  }
  return entries.findLast(
    (entry) => entry.kind === "quiet" && entry.start <= seconds && seconds < entry.end,
  )?.key;
}

/** The parts of `ranges` outside every range of `cut`. */
function without(ranges: Range[], cut: Range[]): Range[] {
  let left = ranges.map((range) => ({ ...range }));
  for (const piece of cut) {
    left = left.flatMap((range) =>
      [
        { start: range.start, end: Math.min(range.end, piece.start) },
        { start: Math.max(range.start, piece.end), end: range.end },
      ].filter((part) => part.start < part.end),
    );
  }
  return left;
}
