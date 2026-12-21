import type { Candidate, Choice, ItemId, Song, TextTime, Track } from "../../desktop/bindings";
import { linkedSong, previewSong } from "../../songs/fixture";
import { formatClock, parseClock } from "../../ui/format";
import type { Row } from "./setlists";
import type { SetlistSource, SongLink, View } from "./source";

/** Made-up songs the preview links and suggests. */
const catalog: SongLink[] = [
  ["첫눈의 노래", "달빛 합창단"],
  ["첫사랑 소나타", "Glass Harbor"],
  ["겨울 산책", "달빛 합창단"],
  ["Paper Lanterns", "Glass Harbor"],
  ["Paper Moon Drive", "Lumen"],
  ["Silver Rain", "Lumen"],
  ["Morning Glass", "Glass Harbor"],
].map(([title, artist], index) => ({
  kind: "work",
  id: `work-${index}`,
  title: title ?? "",
  artist: artist ?? "",
}));

const linked = (title: string) => catalog.filter((song) => song.title === title);

type Line = [text: string, nonSong: boolean, links: SongLink[], placed: boolean, first: boolean];

const comment: Line[] = [
  ["0:00 오프닝", true, [], true, false],
  ["2:10 첫눈의 노래 / 달빛 합창단", false, linked("첫눈의 노래"), true, true],
  ["9:45 Paper Lanterns / Glass Harbor", false, linked("Paper Lanterns"), true, false],
  [
    "17:30 겨울 산책 + Paper Lanterns",
    false,
    [...linked("겨울 산책"), ...linked("Paper Lanterns")],
    true,
    true,
  ],
  ["25:02 MC", true, [], true, false],
  ["31:40 Morning Static / Clover", false, [], true, false],
  ["38:20 Silver Rain / Lumen", false, linked("Silver Rain"), false, false],
];

const chapters: Line[] = [
  ["0:00 시작", true, [], true, false],
  ["2:08 첫눈의 노래", false, linked("첫눈의 노래"), true, true],
  ["17:28 겨울 산책", false, linked("겨울 산책"), true, true],
];

function timesOf(text: string): TextTime[] {
  return [...text.matchAll(/\d+(?::\d{2}){1,2}/g)].map((match) => ({
    start: match.index,
    end: match.index + match[0].length,
    at: parseClock(match[0]) ?? null,
  }));
}

function collected(snapshot: string, lines: Line[]): Row[] {
  return lines.map(([text, nonSong, links, placed, first], line) => {
    const [time = "", ...rest] = text.split(" ");
    const [title = "", artist = null] = rest.join(" ").split(" / ");
    const seconds = parseClock(time) ?? 0;
    return {
      key: { kind: "line", snapshot, line },
      start: { seconds, at: placed ? seconds : null },
      original: null,
      songs: songsOf(links, title, artist, nonSong),
      nonSong,
      links,
      removed: false,
      raw: text,
      first,
    };
  });
}

function songsOf(
  links: SongLink[],
  title: string,
  artist: string | null,
  nonSong: boolean,
): Song[] {
  return links.length === 0 || nonSong
    ? [previewSong(title, nonSong ? null : artist)]
    : links.map(linkedSong);
}

function textOf(rows: Row[]) {
  return rows
    .map((row) => {
      const songs = row.songs.map((song) =>
        song.artist ? `${song.title} / ${song.artist}` : song.title,
      );
      return `${formatClock(row.start?.at ?? 0)} ${songs.join(" + ")}`;
    })
    .join("\n");
}

/** Each placed song runs four minutes or to the next placed row, as if the audio ended it. */
function tracksOf(rows: Row[]): Track[] {
  const placed = rows.filter((row) => !row.removed && row.start?.at != null);
  return placed.flatMap((row, index) => {
    const start = row.start?.at ?? 0;
    const end = Math.min(placed[index + 1]?.start?.at ?? Infinity, start + 240);
    if (row.nonSong) return [];
    const title = row.songs.map((song) => song.title).join(" + ");
    return [{ row: row.key, title, start, end, estimated: row.links.length === 0, audio: null }];
  });
}

/** How long a check by hand takes in the preview. */
const CHECK_MS = 1500;

const key = (choice: Choice) => choice.snapshot ?? `authored:${choice.authored}`;
const byStart = (a: Row, b: Row) => (a.start?.seconds ?? 0) - (b.start?.seconds ?? 0);

/** A setlist that lives in memory, for item `0` with two lists and item `1` with none. */
export function setlistFixture(): SetlistSource {
  const states = new Map<ItemId, { view: View; rows: Map<string, Row[]> }>();
  let made = 0;
  /** When each item's check by hand ends. */
  const checking = new Map<ItemId, number>();

  function state(item: ItemId) {
    let found = states.get(item);
    if (!found) {
      const listed: [Candidate, Row[]][] =
        item === "0"
          ? [
              [
                {
                  choice: { snapshot: "comment" },
                  label: { kind: "comment", author: "@moonlit_notes" },
                  source: "comment",
                  text: comment.map(([text]) => text).join("\n"),
                  times: [],
                  rows: 0,
                },
                collected("comment", comment),
              ],
              [
                {
                  choice: { snapshot: "chapters" },
                  label: { kind: "chapters" },
                  source: "chapters",
                  text: chapters.map(([text]) => text).join("\n"),
                  times: [],
                  rows: 0,
                },
                collected("chapters", chapters),
              ],
            ]
          : [];
      for (const [candidate, list] of listed) {
        // A time the player cannot place stays text.
        const unplaced = new Set(
          list.filter((row) => row.start?.at === null).map((row) => row.start?.seconds),
        );
        candidate.times = timesOf(candidate.text).map((time) =>
          unplaced.has(time.at) ? { ...time, at: null } : time,
        );
      }
      const rows = new Map(listed.map(([candidate, list]) => [key(candidate.choice), list]));
      const shown = listed[0]?.[0].choice ?? null;
      found = {
        view: {
          revision: 0,
          singing: item === "0" || item === "1",
          candidates: listed.map(([candidate]) => candidate),
          shown,
          rows: [],
          tracks: [],
          // Item `1` has analysed sound and no list, so its singing goes unnamed.
          analyzed:
            item === "1"
              ? [{ start: 0, end: 1500 }]
              : item === "0"
                ? [{ start: 0, end: 2400 }]
                : [],
          sung: [],
        },
        rows,
      };
      states.set(item, found);
    }
    return found;
  }

  function refresh(item: ItemId) {
    const { view, rows } = state(item);
    for (const candidate of view.candidates) {
      if (candidate.label.kind !== "authored") continue;
      const list = rows.get(key(candidate.choice)) ?? [];
      candidate.text = textOf(list);
      candidate.times = timesOf(candidate.text);
      candidate.rows = list.length;
    }
    view.rows = view.shown ? [...(rows.get(key(view.shown)) ?? [])].sort(byStart) : [];
    view.tracks =
      item === "1"
        ? [300, 900].map((start, index) => ({
            row: null,
            title: `노래 ${index + 1}`,
            start,
            end: start + 240,
            estimated: false,
            audio: { version: "preview", start },
          }))
        : tracksOf(view.rows);
    return structuredClone(view);
  }

  function authored(item: ItemId, copied: Row[]): Row[] {
    const { view, rows } = state(item);
    const choice = { authored: `list-${++made}` };
    const list = copied.map((row) => ({
      ...structuredClone(row),
      key: { kind: "authored" as const, id: `row-${++made}` },
      original: null,
      raw: "",
    }));
    view.candidates.push({
      choice,
      label: { kind: "authored" },
      source: choice.authored,
      text: "",
      times: [],
      rows: 0,
    });
    rows.set(key(choice), list);
    view.shown = choice;
    return list;
  }

  return {
    view: async (item) => refresh(item),
    edit: async (item, revision, edit) => {
      const { view, rows } = state(item);
      if (revision !== view.revision) throw "changed";
      view.revision += 1;
      const shown = view.shown ? (rows.get(key(view.shown)) ?? []) : [];
      if (edit.kind === "choose") view.shown = edit.choice;
      if (edit.kind === "delete") {
        view.candidates = view.candidates.filter(
          (candidate) => key(candidate.choice) !== key(edit.choice),
        );
        if (view.shown && key(view.shown) === key(edit.choice))
          view.shown = view.candidates[0]?.choice ?? null;
      }
      if (edit.kind === "change") {
        const row = shown.find((found) => JSON.stringify(found.key) === JSON.stringify(edit.row));
        if (!row) throw "changed";
        const change = edit.change;
        if (change.removed !== null && row.key.kind === "authored" && change.removed)
          shown.splice(shown.indexOf(row), 1);
        else if (change.removed !== null) row.removed = change.removed;
        if (change.start?.kind === "at") {
          row.original ??= row.key.kind === "line" ? row.start : null;
          row.start = { seconds: change.start.seconds, at: change.start.seconds };
        } else if (change.start?.kind === "original" && row.original) {
          row.start = row.original;
          row.original = null;
        }
        if (change.nonSong !== null) row.nonSong = change.nonSong;
        if (change.links !== null) row.links = change.links;
        row.songs = songsOf(
          row.links,
          row.songs[0]?.title ?? "",
          row.songs[0]?.artist ?? null,
          row.nonSong,
        );
      }
      if (edit.kind === "add") {
        const own = view.shown?.authored !== undefined && edit.from !== null;
        const list = own ? shown : authored(item, edit.from ? shown.filter((r) => !r.removed) : []);
        const added = edit.row;
        list.push({
          key: { kind: "authored", id: `row-${++made}` },
          start: added.start === null ? null : { seconds: added.start, at: added.start },
          original: null,
          songs: songsOf(added.links, added.title, added.artist, added.nonSong),
          nonSong: added.nonSong,
          links: added.links,
          removed: false,
          raw: "",
          first: false,
        });
      }
      if (edit.kind === "singing") view.singing = edit.on;
      if (edit.kind === "done" && view.shown?.authored !== undefined && shown.length === 0) {
        const empty = key(view.shown);
        view.candidates = view.candidates.filter((candidate) => key(candidate.choice) !== empty);
        view.shown = view.candidates[0]?.choice ?? null;
      }
      return refresh(item);
    },
    suggest: async (query) => {
      const start = query.trim().toLowerCase();
      return structuredClone(
        catalog.filter((song) => song.title.toLowerCase().startsWith(start)).slice(0, 8),
      );
    },
    createSong: async (title, artist) => ({ kind: "user", id: `user-${++made}`, title, artist }),
    refresh: async (item) => {
      checking.set(item, Date.now() + CHECK_MS);
      return { state: "waiting" };
    },
    check: async (item) => {
      const until = checking.get(item);
      if (until === undefined) return { state: "idle" };
      if (Date.now() < until) return { state: "waiting" };
      checking.delete(item);
      // Item `2` stands for a broadcast that YouTube keeps refusing for now.
      return item === "2"
        ? { state: "failed", failure: "limited", retrying: true }
        : { state: "idle" };
    },
  };
}
