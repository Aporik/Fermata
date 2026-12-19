import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal } from "solid-js";
import type {
  Choice,
  ItemId,
  NewRow_Deserialize,
  Row_Serialize,
  SongLink_Deserialize,
} from "../../desktop/bindings";
import { CHANGED, type Edit, type SetlistSource, type SongLink, type View } from "./source";

export type Row = Row_Serialize;
type NewRow = NewRow_Deserialize;

/** What the watch page plays, as the setlist reads and moves it. In the item's clock. */
export interface Playback {
  position: () => number;
  /** 0 until known. */
  duration: () => number;
  seek: (seconds: number) => void;
}

/** The setlist of one item, and the edits the panel makes to it. */
export interface Setlists {
  source: SetlistSource;
  view: () => View | undefined;
  /** The item is tagged as singing or has a list. */
  visible: () => boolean;
  /** The shown list's rows by start, removed ones included. A new list starts with none. */
  rows: () => Row[];
  editing: () => boolean;
  /** Starts editing the shown list. */
  edit: () => void;
  /** Starts editing a new list, which the first row creates. */
  write: () => void;
  /** Leaves editing, which drops a list left empty. */
  finish: () => void;
  /** Saves an edit, after any still on its way. `false` when it failed, which a toast says. */
  apply: (edit: Edit) => Promise<boolean>;
  /** Adds a row to the shown list, copying a collected one first. */
  add: (row: NewRow) => Promise<boolean>;
  /** Reads the setlist again. */
  reload: () => Promise<View | undefined>;
}

export function createSetlists(options: { item: () => ItemId; source: SetlistSource }) {
  const [view, setView] = createSignal<View>();
  const [mode, setMode] = createSignal<"view" | "edit" | "write">("view");
  // The view edits are made on, which a read right after `setView` would not see yet.
  let latest: View | undefined;
  let queue: Promise<unknown> = Promise.resolve();

  function show(found: View) {
    latest = found;
    setView(found);
  }

  createEffect(options.item, (item) => {
    let current = true;
    latest = undefined;
    setView(undefined);
    setMode("view");
    options.source.view(item).then(
      (found) => {
        if (current) show(found);
      },
      (error: unknown) => {
        if (current) toast.error("세트리스트를 불러오지 못했어요.", { description: String(error) });
      },
    );
    return () => {
      current = false;
    };
  });

  async function reload() {
    try {
      const found = await options.source.view(options.item());
      show(found);
      return found;
    } catch (error) {
      toast.error("세트리스트를 불러오지 못했어요.", { description: String(error) });
      return undefined;
    }
  }

  function apply(edit: Edit) {
    const run = queue.then(async () => {
      if (!latest) return false;
      try {
        show(await options.source.edit(options.item(), latest.revision, edit));
        return true;
      } catch (error) {
        if (String(error) === CHANGED) {
          await reload();
          toast.error("세트리스트가 바뀌어 다시 불러왔어요.");
        } else toast.error("세트리스트를 저장하지 못했어요.", { description: String(error) });
        return false;
      }
    });
    queue = run;
    return run;
  }

  const setlists: Setlists = {
    source: options.source,
    view,
    visible: createMemo(() => {
      const found = view();
      return found !== undefined && (found.singing || found.candidates.length > 0);
    }),
    rows: createMemo(() => (mode() === "write" ? [] : (view()?.rows ?? []))),
    editing: () => mode() !== "view",
    edit: () => setMode("edit"),
    write: () => setMode("write"),
    finish() {
      const fresh = mode() === "write";
      setMode("view");
      if (!fresh) void apply({ kind: "done" });
    },
    apply,
    async add(row) {
      const from = mode() === "write" ? null : (latest?.shown ?? null);
      const added = await apply({ kind: "add", from, row });
      if (added) setMode((now) => (now === "write" ? "edit" : now));
      return added;
    },
    reload,
  };
  return setlists;
}

export function sameChoice(a: Choice | null | undefined, b: Choice | null | undefined) {
  if (!a || !b) return false;
  return a.snapshot === b.snapshot && a.authored === b.authored;
}

/** A link as an edit sends it back. */
export function sent(link: SongLink): SongLink_Deserialize {
  return { ...link, recording: link.recording ?? null };
}

export function sameSong(a: SongLink, b: SongLink) {
  return a.kind === b.kind && a.id === b.id;
}

/** The row is a song the setlist could not tie to a known one. */
export const unlinked = (row: Row) => !row.nonSong && row.links.length === 0;

/** The row has a time on the item's clock, which the player can seek to. */
export const placed = (row: Row) => row.start?.at != null;

/** `title - artist` per song, one per line. */
export function songText(row: Row) {
  return row.songs
    .map((song) => (song.artist ? `${song.title} - ${song.artist}` : song.title))
    .join("\n");
}
