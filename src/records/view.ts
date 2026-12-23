import type {
  Clip,
  ItemId,
  LibraryItem,
  RecordsDto,
  ScreenshotDto,
  UserWorkDto,
} from "../desktop/bindings";
import { matches, wordsOf } from "../organize/fold";

/** What every record knows of the video it comes from. */
interface Source {
  id: ItemId;
  /** Missing once the Archive no longer holds it. */
  item: LibraryItem | undefined;
}

export interface Shot extends Source {
  shot: ScreenshotDto;
  title: string;
  /** When it was taken, in milliseconds. One without its PNG borrows it from the next older one. */
  at: number | undefined;
}

export interface ItemClip extends Source {
  clip: Clip;
  /** The item has a picture. */
  video: boolean;
  /** When it was made, in milliseconds. */
  made: number;
}

export interface Note extends Source {
  text: string;
  edited: string;
}

/** What the items edited on this screen hold now. */
export type Saved = ReadonlyMap<ItemId, Pick<UserWorkDto, "notes" | "clips">>;

/** The title of a record's video. */
export const titleOf = ({ item }: Source) => item?.title ?? "아카이브에 없는 항목";

export function shotsOf(found: RecordsDto, items: Map<ItemId, LibraryItem>): Shot[] {
  const times = found.screenshots.map(({ taken }) => (taken ? Date.parse(taken) : undefined));
  let known: number | undefined;
  for (let index = times.length - 1; index >= 0; index--) known = times[index] ??= known;
  // The oldest ones have none older, so they take the next newer one.
  const oldest = times.findLast((time) => time !== undefined);
  return found.screenshots.map((shot, index) => {
    const item = items.get(shot.item);
    return {
      id: shot.item,
      item,
      shot,
      // The file is named after the video, which the Archive may no longer hold.
      title: item?.title ?? shot.file.replace(/\.png$/i, ""),
      at: times[index] ?? oldest,
    };
  });
}

export function clipsOf(
  found: RecordsDto,
  items: Map<ItemId, LibraryItem>,
  saved: Saved,
): ItemClip[] {
  return found.work.flatMap(({ item: id, video, clips, edited }) => {
    // A clip that an earlier build saved has no time. It counts as made with the next clip that
    // has one, else when the item's records last changed.
    let made = Date.parse(edited);
    return (saved.get(id)?.clips ?? clips)
      .toReversed()
      .map((clip) => {
        if (clip.created) made = Date.parse(clip.created);
        return { id, item: items.get(id), video, clip, made };
      })
      .toReversed();
  });
}

export function notesOf(found: RecordsDto, items: Map<ItemId, LibraryItem>, saved: Saved): Note[] {
  return found.work.flatMap(({ item: id, notes, edited }) => {
    const text = (saved.get(id)?.notes ?? notes).trim();
    return text ? [{ id, item: items.get(id), text, edited }] : [];
  });
}

/** What the person narrows every tab to. */
export interface Narrowing {
  query: string;
  /** Empty for every channel. */
  channel: string;
}

/** Keeps the records whose own words, video title and channel name hold every word searched. */
export function narrow<T extends Source>(
  records: T[],
  { query, channel }: Narrowing,
  own: (record: T) => string,
): T[] {
  const words = wordsOf(query);
  return records.filter(
    (record) =>
      (!channel || record.item?.channel === channel) &&
      (!words.length || matches(words, own(record), record.item?.title, record.item?.channelName)),
  );
}

/** The channels that `items` belong to, by name. */
export function channelsOf(items: LibraryItem[]) {
  const names = new Map(items.map((item) => [item.channel, item.channelName]));
  return [...names]
    .map(([value, label]) => ({ value, label }))
    .sort((a, b) => collator.compare(a.label, b.label));
}

const collator = new Intl.Collator("ko-KR", { numeric: true });

export type ShotSort = "newest" | "oldest" | "video";
export type ClipSort = "newest" | "oldest" | "name" | "longest";
export type NoteSort = "newest" | "oldest" | "title";

/** Screenshots under one heading. */
export interface ShotGroup {
  key: string;
  label: string;
  shots: Shot[];
}

const DAY = 86_400_000;
/** Days that still have a heading of their own, and months after which a year is enough. */
const DAYS = 30;
const MONTHS = 24;

const midnight = (date: Date) =>
  new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
const weekday = new Intl.DateTimeFormat("ko-KR", { weekday: "long" });

/** `오늘`, `어제`, a day, a month or a year, coarser the longer ago `at` is. */
export function periodOf(at: number, now: Date): string {
  const date = new Date(at);
  // A day with a clock change has another length.
  const days = Math.round((midnight(now) - midnight(date)) / DAY);
  if (days <= 0) return "오늘";
  if (days === 1) return "어제";
  const [year, month] = [date.getFullYear(), date.getMonth() + 1];
  const named = year === now.getFullYear() ? "" : `${year}년 `;
  if (days < DAYS) return `${named}${month}월 ${date.getDate()}일 ${weekday.format(date)}`;
  const months = (now.getFullYear() - year) * 12 + now.getMonth() + 1 - month;
  return months < MONTHS ? `${named}${month}월` : `${year}년`;
}

export function groupShots(shots: Shot[], sort: ShotSort, now: Date): ShotGroup[] {
  const groups = new Map<string, ShotGroup>();
  const newest = shots.toSorted((a, b) => (b.at ?? 0) - (a.at ?? 0));
  for (const shot of sort === "oldest" ? newest.toReversed() : newest) {
    const label =
      sort === "video" ? shot.title : shot.at === undefined ? "날짜 미상" : periodOf(shot.at, now);
    // Two videos may share a title.
    const key = sort === "video" ? shot.id : label;
    const group = groups.get(key);
    if (group) group.shots.push(shot);
    else groups.set(key, { key, label, shots: [shot] });
  }
  if (sort === "video")
    for (const group of groups.values())
      group.shots.sort((a, b) => (a.shot.seconds ?? 0) - (b.shot.seconds ?? 0));
  return [...groups.values()];
}

/** Seconds a clip lasts. */
export const lengthOf = ({ start, end }: Clip) => Math.max((end ?? 0) - (start ?? 0), 0);

/** Of clips made at one time, the later one of `clips` counts as the newer. */
export function sortClips(clips: ItemClip[], sort: ClipSort): ItemClip[] {
  switch (sort) {
    case "newest":
      return clips.toReversed().sort((a, b) => b.made - a.made);
    case "oldest":
      return sortClips(clips, "newest").toReversed();
    case "name":
      return clips.toSorted((a, b) => collator.compare(a.clip.name, b.clip.name));
    case "longest":
      return clips.toSorted((a, b) => lengthOf(b.clip) - lengthOf(a.clip));
    default: {
      const _exhaustive: never = sort;
      return _exhaustive;
    }
  }
}

/** `notes` come with the last edited first. */
export function sortNotes(notes: Note[], sort: NoteSort): Note[] {
  if (sort === "newest") return notes;
  if (sort === "oldest") return notes.toReversed();
  return notes.toSorted((a, b) => collator.compare(titleOf(a), titleOf(b)));
}

/** A note as copied elsewhere, under the title of its video. */
export const copiedNote = (note: Note) => `${titleOf(note)}\n${note.text}`;
