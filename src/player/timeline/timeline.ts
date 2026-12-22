import type { Range as RangeDto, TalkSegment as SegmentDto } from "../../desktop/bindings";
import type { Row as SongRow } from "../setlists/setlists";
import { playingAt, rowKey, trackKey, type Track } from "../tracks";
import { holdsAll, matches } from "../transcripts/find";
import type { Row } from "../transcripts/source";

/** A stretch of the bar, start inclusive and end exclusive. */
export interface Range {
  start: number;
  end: number;
}

/** A talk segment with its bounds known. */
export type TalkSegment = SegmentDto & Range;

/** Segments whose bounds are numbers, which the desktop always sends. */
export function boundedSegments(found: SegmentDto[]): TalkSegment[] {
  return found.flatMap((segment) => {
    const { start, end } = segment;
    return start !== null && end !== null && start < end ? [{ ...segment, start, end }] : [];
  });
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
  | { kind: "talk"; key: string; start: number; end: number; segment: TalkSegment; rows: Row[] }
  /** Rows outside every talk segment, between the same neighbours. */
  | { kind: "range"; key: string; start: number; end: number; rows: Row[] }
  /** Analysed sound without singing, where nothing was transcribed. */
  | { kind: "quiet"; key: string; start: number; end: number }
  /** Rows without a place on the bar. */
  | { kind: "untimed"; key: string; rows: Row[] };

/** A range of rows outside talk segments spans at most this long before the next begins. */
const RANGE_SECONDS = 300;
/** Analysed stretches shorter than this are left out. */
const QUIET_SECONDS = 1;

export function timeline(input: {
  /** The shown setlist's rows by start, removed ones only while editing. */
  songs: SongRow[];
  tracks: Track[];
  /** On the bar. Empty where none apply, such as online. */
  talk: TalkSegment[];
  /** The shown transcript's rows, hidden ones only while editing. */
  rows: Row[];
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
  const singing = songRanges(input.tracks);
  const talk = [...input.talk].sort((a, b) => a.start - b.start);
  const claimed = new Set<string>();
  for (const segment of talk) {
    // Saved bounds are whole milliseconds, and a row overlapping the previous segment stays there.
    const from = millis(segment.start);
    const to = millis(segment.end);
    const rows = input.rows.filter((row) => {
      const at = row.start.at;
      if (at == null || row.kind === "skipped" || claimed.has(row.key)) return false;
      return from <= millis(at) && millis(at) < to;
    });
    for (const row of rows) claimed.add(row.key);
    placed.push({
      order: segment.start,
      entry: {
        kind: "talk",
        // By ID alone, so an open segment stays open when an edit moves its bounds.
        key: `talk:${segment.id}`,
        start: segment.start,
        end: segment.end,
        segment,
        rows,
      },
    });
  }
  const bounds = [
    ...placed.flatMap(({ entry }) =>
      entry.kind === "song" && entry.at !== undefined ? [entry.at] : [],
    ),
    ...talk.map((segment) => segment.start),
  ].sort((a, b) => a - b);
  const loose = input.rows.filter(
    (row) =>
      row.start.at != null &&
      !claimed.has(row.key) &&
      !(row.kind === "skipped" && overlaps(singing, row.start.at, row.end.at ?? row.start.at)),
  );
  for (const rows of ranges(loose, bounds)) {
    const first = rows[0];
    if (!first) continue;
    const start = first.start.at ?? 0;
    placed.push({
      order: start,
      entry: {
        kind: "range",
        // By time, so editing or hiding the first row keeps the range open.
        key: `range:${millis(start)}`,
        start,
        end: Math.max(...rows.map((row) => row.end.at ?? row.start.at ?? start)),
        rows,
      },
    });
  }
  if (input.rows.length === 0 && talk.length === 0) {
    for (const range of without(input.analyzed, singing)) {
      if (range.end - range.start < QUIET_SECONDS) continue;
      placed.push({
        order: range.start,
        entry: {
          kind: "quiet",
          key: `quiet:${millis(range.start)}`,
          start: range.start,
          end: range.end,
        },
      });
    }
  }
  // Songs come first at a shared start, since they take the highlight.
  const rank = (entry: Entry) => (entry.kind === "song" ? 0 : 1);
  const entries = placed
    .sort((a, b) => a.order - b.order || rank(a.entry) - rank(b.entry))
    .map(({ entry }) => entry);
  const untimed = input.rows.filter((row) => row.start.at == null);
  if (untimed.length > 0) entries.push({ kind: "untimed", key: "untimed", rows: untimed });
  return entries;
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

/**
 * The entry that plays at `seconds`. A song takes precedence over talk it overlaps, as after a
 * later setlist edit.
 */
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
    (entry) =>
      (entry.kind === "talk" || entry.kind === "range" || entry.kind === "quiet") &&
      entry.start <= seconds &&
      seconds < entry.end,
  )?.key;
}

/** The entry that holds a transcript row. */
export function entryOf(entries: Entry[], row: string): string | undefined {
  return entries.find((entry) => "rows" in entry && entry.rows.some((found) => found.key === row))
    ?.key;
}

/** A talk segment's text, which find reads. */
function paragraph(segment: TalkSegment) {
  return segment.sentences.map((sentence) => sentence.text).join(" ");
}

/** The segment's heading and paragraph hold every word, so find stops there and marks them. */
export function segmentHolds(segment: TalkSegment, words: string[]) {
  return segment.heading !== null && holdsAll(`${segment.heading}\n${paragraph(segment)}`, words);
}

function millis(seconds: number) {
  return Math.round(seconds * 1000);
}

/** What find steps through, in timeline order: a segment's heading and paragraph, or a row. */
export type Found = { entry: string; row: string | undefined };

export function find(entries: Entry[], words: string[]): Found[] {
  if (words.length === 0) return [];
  const found: Found[] = [];
  for (const entry of entries) {
    if (entry.kind === "talk" && segmentHolds(entry.segment, words))
      found.push({ entry: entry.key, row: undefined });
    if (!("rows" in entry)) continue;
    for (const row of entry.rows)
      if (row.kind !== "skipped" && matches(row.text, words))
        found.push({ entry: entry.key, row: row.key });
  }
  return found;
}

/**
 * The rows a search hit names: the one that starts at `at`, and with `joined` the next shown row
 * of the same source, which may lie in another entry.
 */
export function hitRows(rows: Row[], at: number, joined: boolean): string[] {
  const shown = rows.filter((row) => row.kind !== "hidden" && row.kind !== "skipped");
  const index = shown.findIndex(
    (row) => row.start.at != null && Math.abs(row.start.at - at) < 0.01,
  );
  const first = shown[index];
  if (!first) return [];
  const next = joined ? shown[index + 1] : undefined;
  return next ? [first.key, next.key] : [first.key];
}

/** The bar's singing, which only tracks bound. */
function songRanges(tracks: Track[]): Range[] {
  return tracks.map((track) => ({ start: track.start, end: track.end }));
}

function overlaps(ranges: Range[], start: number, end: number) {
  return ranges.some((range) => range.start < Math.max(end, start + 0.001) && start < range.end);
}

/** `rows` cut wherever a song or talk segment starts between them, or a range grows too long. */
function ranges(rows: Row[], bounds: number[]): Row[][] {
  const groups: Row[][] = [];
  let group: Row[] = [];
  let from = 0;
  for (const row of rows) {
    const at = row.start.at ?? 0;
    const crossed = bounds.some((bound) => from < bound && bound <= at);
    if (group.length > 0 && (crossed || at - from >= RANGE_SECONDS)) {
      groups.push(group);
      group = [];
    }
    if (group.length === 0) from = at;
    group.push(row);
  }
  if (group.length > 0) groups.push(group);
  return groups;
}

/** The parts of `ranges` outside every range of `cut`. */
export function without(ranges: Range[], cut: Range[]): Range[] {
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
