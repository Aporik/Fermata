import { formatPublished } from "../channels/date";
import type {
  ChannelMemoryOverview,
  ChannelMoment,
  ChannelTerm,
  ItemId,
  ItemMemoryDetail,
  MemoryContext,
  MemoryContextLine,
  MemoryDetailMoment,
  MemoryDistribution,
  MemoryHit,
  MemoryItemInfo,
  MemoryLine,
  MemorySearchResults,
  MemorySong,
  MemoryStream,
  MomentKind,
  PeriodFilter,
  ReadAloudMatch,
  SongRelation,
} from "../desktop/bindings";
import { playHref } from "../player/playlist/playlist";
import { formatClock } from "../ui/format";

/** A broadcast with what its row and the preview need. */
export type Broadcast = MemoryItemInfo & { item: ItemId };

/** Words said, with their Korean where it is saved. */
export type Said = Pick<MemoryLine, "text" | "textKo">;

/** What the list on the left shows for what was asked. */
export type Found =
  | { kind: "streams"; streams: MemoryStream[] }
  | { kind: "moments"; moments: ChannelMoment[] }
  | { kind: "search"; results: MemorySearchResults };

/** A row of the list. Its key holds across reads. */
export type Row = { key: string } & (
  | { kind: "stream"; stream: MemoryStream }
  | { kind: "moment"; moment: ChannelMoment }
  | { kind: "hit"; hit: MemoryHit }
  | { kind: "spread"; stream: MemoryDistribution }
  | { kind: "term"; term: ChannelTerm }
);

/** The rows of `found`. Broadcasts keep to those with `song`. `spread` lists broadcasts, not hits. */
export function rowsOf(found: Found, options: { song?: string; spread: boolean }): Row[] {
  switch (found.kind) {
    case "streams":
      return found.streams
        .filter(({ songs }) => options.song === undefined || songs.includes(options.song))
        .map((stream) => ({ key: stream.item, kind: "stream", stream }));
    case "moments":
      return found.moments.map((moment) => ({
        key: `${moment.item} ${moment.tS} ${moment.label}`,
        kind: "moment",
        moment,
      }));
    case "search":
      return options.spread
        ? found.results.streams.map((stream) => ({ key: stream.item, kind: "spread", stream }))
        : found.results.hits.map((hit) => ({
            key: `${hit.item} ${hit.chunkIdx} ${hit.lineIdx}`,
            kind: "hit",
            hit,
          }));
    default: {
      const _exhaustive: never = found;
      return _exhaustive;
    }
  }
}

/** The row `delta` steps from `key`, stopping at both ends. */
export function rowBeside<T extends { key: string }>(
  rows: T[],
  key: string | undefined,
  delta: number,
): T | undefined {
  const at = rows.findIndex((row) => row.key === key);
  return rows[Math.min(Math.max(at + delta, 0), rows.length - 1)];
}

/** Seconds that one cell of a broadcast's strip covers. */
const CELL = 300;
/** Seconds of script on each side of a moment. */
const REACH = 60;

/** The place in a broadcast that the reader opens the script at. */
export interface Scene {
  broadcast: Broadcast;
  /** Where the preview starts. */
  at: number;
  /** The script covers this many seconds on both sides of `center`. */
  center: number;
  reach: number;
  /** What was said there, unless the person chose a stretch of time. */
  said?: Said;
}

/** Where the search matches a broadcast best. */
function peakOf(stream: MemoryDistribution): number {
  const best = stream.cells.reduce<MemoryDistribution["cells"][number] | undefined>(
    (peak, cell) => ((cell.intensity ?? 0) > (peak?.intensity ?? 0) ? cell : peak),
    undefined,
  );
  return best?.startS ?? 0;
}

/** The scene of a line of `broadcast`. */
export function sceneAround(broadcast: Broadcast, line: Said & Pick<MemoryLine, "startS">): Scene {
  const at = line.startS ?? 0;
  return { broadcast, at, center: at, reach: REACH, said: line };
}

/** The scene of a hit, a moment, or the cell of a strip that starts at `cell`. */
export function sceneOf(row: Row, cell?: number): Scene | undefined {
  switch (row.kind) {
    case "moment": {
      const { tS, quote, quoteKo } = row.moment;
      return sceneAround(row.moment, { startS: tS, text: quote, textKo: quoteKo });
    }
    case "hit":
      return sceneAround(row.hit, row.hit.line);
    case "spread": {
      const at = cell ?? peakOf(row.stream);
      return { broadcast: row.stream, at, center: at + CELL / 2, reach: CELL / 2 };
    }
    case "stream":
    case "term":
      return undefined;
    default: {
      const _exhaustive: never = row;
      return _exhaustive;
    }
  }
}

/** A line of the script, or a song that starts between the lines. */
export type ScriptRow =
  | {
      kind: "line";
      start: number;
      line: MemoryContextLine;
      /** The chat messages that the line reads. */
      read: ReadAloudMatch[];
    }
  | { kind: "song"; start: number; song: MemorySong };

/** The chat messages that the line at `idx` reads, whole or in part. */
export function readBy(matches: ReadAloudMatch[], idx: number): ReadAloudMatch[] {
  return matches.filter(({ lineIdx, endLineIdx }) => lineIdx <= idx && idx <= endLineIdx);
}

/** The lines with the songs between them, in time order. */
export function scriptOf({ lines, songs, readAloud }: MemoryContext): ScriptRow[] {
  const rows: ScriptRow[] = [
    ...songs.map((song): ScriptRow => ({ kind: "song", start: song.startS ?? 0, song })),
    ...lines.map((line): ScriptRow => ({
      kind: "line",
      start: line.startS ?? 0,
      line,
      read: readBy(readAloud, line.idx),
    })),
  ];
  // The sort is stable, so a song stands before the line that starts with it.
  return rows.toSorted((a, b) => a.start - b.start);
}

/** The line said at `seconds`, or the last one before. */
export function lineAt<T extends MemoryLine>(lines: T[], seconds: number): T | undefined {
  // A seek lands a little before the line it was asked for.
  return lines.findLast(({ startS }) => (startS ?? 0) <= seconds + 0.05);
}

const momentKinds: Record<MomentKind, string> = {
  fan_stamp: "팬 표시",
  announcement: "공지",
  reaction_peak: "채팅 반응",
  song_talk: "노래 곁의 말",
  qa: "질문·답변",
  summary_topic: "주제",
};

interface About {
  text: string;
  /** Absent where it is Korean. */
  lang?: "ja";
}

export interface Highlight {
  at: number;
  /** What makes it one, in a word, and the song that it is about. */
  label: string;
  /** What it is about, such as the topic or the question. */
  about?: About;
  said?: Said;
}

/** What a moment's label says beside its quote. */
function aboutOf({ kind, label }: MemoryDetailMoment): About | undefined {
  switch (kind) {
    case "fan_stamp":
    case "qa":
      return label ? { text: label, lang: "ja" } : undefined;
    case "song_talk":
      return label ? { text: label } : undefined;
    // Their labels are a keyword, a count of messages, and what the summary shows.
    case "announcement":
    case "reaction_peak":
    case "summary_topic":
      return undefined;
    default: {
      const _exhaustive: never = kind;
      return _exhaustive;
    }
  }
}

/** The moments worth a row, each once. Topics show with the summary instead. */
export function highlightsOf(moments: MemoryDetailMoment[]): Highlight[] {
  const seen = new Set<string>();
  return moments.flatMap((moment) => {
    const { kind, tS, quote, quoteKo, songTitle } = moment;
    const [about, text] = [aboutOf(moment), quote.trim()];
    const key = `${about?.text ?? ""}\n${text}`;
    if (kind === "summary_topic" || !(about || text) || seen.has(key)) return [];
    seen.add(key);
    // A topic without talk near it quotes itself.
    const said = text && text !== about?.text ? { text: quote, textKo: quoteKo } : undefined;
    const song = kind === "song_talk" && songTitle ? ` · ♪ ${songTitle}` : "";
    return [{ at: tS ?? 0, label: momentKinds[kind] + song, about, said }];
  });
}

/** The day a broadcast aired, such as `12월 3일`. */
export function dayOf(date: string | null): string {
  return formatPublished(date === null ? null : { precision: "day", on: date }).label;
}

/** The song around a line, where one is close. */
export function songBeside(
  line: Pick<MemoryLine, "afterSong" | "beforeSong">,
  title: string | null,
): string | undefined {
  if (!title) return undefined;
  if (line.afterSong) return `${title} 직후`;
  return line.beforeSong ? `${title} 직전` : undefined;
}

export const relations: { value: SongRelation; label: string }[] = [
  { value: "same_stream", label: "같은 방송" },
  { value: "after_song", label: "곡 직후" },
  { value: "before_song", label: "곡 직전" },
];

/** Fewer questions than this make a thin list. */
const QUESTIONS = 5;
/** Fewer messages than this make a thin list. */
const MESSAGES = 3;

/** What the list shows while nothing is searched. */
export type Browse = "streams" | "qa" | "song_talk" | "announcements" | "terms";
/** What a search keeps to. */
export type Scope = "all" | "qa" | "song_talk" | "announcement";
/** What the reader shows of a broadcast. */
export type Pane = "gist" | "chat" | "songs";

interface Choice<T> {
  value: T;
  label: string;
}
type Counts = Pick<ChannelMemoryOverview, "qaCount" | "songTalkCount">;

/** The kinds of moment that only some channels have enough of. */
function someKinds({ qaCount, songTalkCount }: Counts): Choice<"qa" | "song_talk">[] {
  return [
    ...(qaCount >= QUESTIONS ? [{ value: "qa" as const, label: momentKinds.qa }] : []),
    ...(songTalkCount > 0 ? [{ value: "song_talk" as const, label: momentKinds.song_talk }] : []),
  ];
}

export function browsesOf(counts: Counts): Choice<Browse>[] {
  return [
    { value: "streams", label: "방송별" },
    ...someKinds(counts),
    { value: "announcements", label: momentKinds.announcement },
    { value: "terms", label: "자주 나온 말" },
  ];
}

export function scopesOf(counts: Counts): Choice<Scope>[] {
  return [
    { value: "all", label: "전체" },
    ...someKinds(counts),
    { value: "announcement", label: momentKinds.announcement },
  ];
}

export function panesOf({
  readAloud,
  songs,
}: Pick<ItemMemoryDetail, "readAloud" | "songs">): Choice<Pane>[] {
  const panes: Choice<Pane>[] = [{ value: "gist", label: "핵심" }];
  if (readAloud.length >= MESSAGES) panes.push({ value: "chat", label: "읽은 채팅" });
  if (songs.length) panes.push({ value: "songs", label: "노래" });
  return panes;
}

/** The periods to choose from: all, the last days, and each month with a broadcast. */
export function periodsOf(
  months: ChannelMemoryOverview["availableMonths"],
): { value: string; label: string; period: PeriodFilter }[] {
  return [
    { value: "all", label: "전체", period: "all" },
    { value: "7", label: "최근 7일", period: { last_days: 7 } },
    { value: "30", label: "최근 30일", period: { last_days: 30 } },
    ...months.map(({ year, month }) => ({
      value: `${year}-${month}`,
      label: `${year}년 ${month}월`,
      period: { month: { year, month } },
    })),
  ];
}

/**
 * Where Watch opens a broadcast, at `seconds` or where it was left. An unsaved one plays online.
 */
export function watchHref({ item, hasMedia }: Broadcast, seconds = 0): string {
  const at = Math.floor(seconds);
  return `${playHref({ item, online: !hasMedia })}${at > 0 ? `@${at}` : ""}`;
}

/** A line for the item's notes, with its time as `재생 위치 넣기` writes it, which links there. */
export function noteLine(seconds: number, { text, textKo }: Said): string {
  return `${formatClock(seconds)} ${(textKo ?? text).replace(/\s+/g, " ").trim()}`;
}
