import { createSignal, createStore } from "solid-js";
import { formatClock, parseClock } from "../../ui/format";
import { knownSongs, setlistTexts, sungBefore } from "./watch-fixtures";

export interface SongInfo {
  title: string;
  artist: string;
}

/** One entry of a setlist: a song, or something else such as a talk. */
export interface Line extends SongInfo {
  id: number;
  at: number;
  /** The time before any edit. */
  foundAt: number;
  /** What the source says. Empty for an entry the user added. */
  text: string;
  song: boolean;
  /** Whether the song points to one of the known songs. */
  linked: boolean;
  removed: boolean;
}

export interface Setlist {
  id: number;
  source: string;
  /** `own` is written by the user, the others are collected. */
  kind: "comment" | "chapters" | "own";
  text: string;
  lines: Line[];
}

export type Setlists = ReturnType<typeof createSetlists>;

let lastId = 0;
const nextId = () => ++lastId;

function readLines(text: string): Line[] {
  return text.split("\n").flatMap((line) => {
    const [, clock, title, artist] = /^(\S+)\s+(.+?)(?:\s+\/\s+(.+))?$/.exec(line) ?? [];
    const at = parseClock(clock ?? "");
    if (at === undefined) return [];
    const known = knownSongs.find((song) => song.title === title);
    return {
      id: nextId(),
      at,
      foundAt: at,
      text: line,
      title,
      artist: known?.artist ?? artist ?? "",
      song: Boolean(known ?? artist),
      linked: Boolean(known),
      removed: false,
    };
  });
}

/** Whether the channel sings the song for the first time here. */
export const isNew = (line: Line) => line.song && !sungBefore.includes(line.title);

const byTime = (a: Line, b: Line) => a.at - b.at;

export function setlistText(setlist: Setlist) {
  if (setlist.kind !== "own") return setlist.text;
  return setlist.lines
    .filter((line) => !line.removed)
    .sort(byTime)
    .map((line) =>
      [`${formatClock(line.at)} ${line.title}`, line.artist].filter(Boolean).join(" / "),
    )
    .join("\n");
}

/** The setlists of one video, the one in use, and its edits. Nothing outlives the screen. */
export function createSetlists() {
  const collected = setlistTexts.map(({ source, kind, text }) => ({
    id: nextId(),
    source,
    kind,
    text,
    lines: readLines(text),
  }));
  const [all, setAll] = createStore<Setlist[]>(collected);
  const [songs, setSongs] = createSignal(knownSongs);
  const [usedId, setUsedId] = createSignal<number | undefined>(collected[0]?.id);
  const [editing, setEditing] = createSignal(false);
  let usedBefore: number | undefined;

  const used = () => all.find((setlist) => setlist.id === usedId());
  const lines = () => [...(used()?.lines ?? [])].sort(byTime);

  /** Puts a list of the user's own in front of the collected one, which stays available. */
  function startOwn(lines: Line[]) {
    const id = nextId();
    usedBefore = usedId();
    setAll((draft) => void draft.push({ id, source: "직접 작성", kind: "own", text: "", lines }));
    setUsedId(id);
  }

  function change(id: number, values: Partial<Line>) {
    setAll((draft) => {
      const line = draft
        .find((setlist) => setlist.id === usedId())
        ?.lines.find((other) => other.id === id);
      if (line) Object.assign(line, values);
    });
  }

  function drop(id: number) {
    const rest = all.filter((setlist) => setlist.id !== id);
    if (usedId() === id)
      setUsedId((rest.find((setlist) => setlist.id === usedBefore) ?? rest[0])?.id);
    setAll((draft) => {
      const index = draft.findIndex((setlist) => setlist.id === id);
      draft.splice(index, 1);
    });
  }

  return {
    all,
    songs,
    used,
    lines,
    editing,
    use: (id: number) => void setUsedId(id),
    drop,
    change,
    edit: () => void setEditing(true),
    write: () => {
      startOwn([]);
      setEditing(true);
    },
    /** Returns the id of the new line. */
    add: (at: number, info: SongInfo, song: boolean) => {
      const line: Line = {
        id: nextId(),
        at,
        foundAt: at,
        text: "",
        ...info,
        song,
        linked: song,
        removed: false,
      };
      const current = used();
      if (current?.kind === "own") {
        setAll(
          (draft) => void draft.find((setlist) => setlist.id === current.id)?.lines.push(line),
        );
      } else {
        startOwn([...(current?.lines ?? []).map((other) => ({ ...other })), line]);
      }
      return line.id;
    },
    addSong: (song: SongInfo) => void setSongs((before) => [...before, song]),
    finish: () => {
      const current = used();
      if (current?.kind === "own") {
        if (current.lines.every((line) => line.removed)) drop(current.id);
        else {
          setAll((draft) => {
            const own = draft.find((setlist) => setlist.id === current.id)?.lines ?? [];
            for (let index = own.length - 1; index >= 0; index--) {
              if (own[index].removed) own.splice(index, 1);
            }
          });
        }
      }
      setEditing(false);
    },
  };
}
