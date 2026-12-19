import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import type {
  Choice,
  ItemId,
  NewRow_Deserialize,
  Row_Serialize,
  SongLink_Deserialize,
} from "../../desktop/bindings";
import {
  CHANGED,
  type Clock,
  type Edit,
  type SetlistSource,
  type SongLink,
  type View,
} from "./source";

export type Row = Row_Serialize;
type NewRow = NewRow_Deserialize;

/** What the watch page plays, as the setlist reads and moves it. On the clock the player plays. */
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
  apply: (edit: Edit | ((now: View) => Edit)) => Promise<boolean>;
  /** Adds a row to the shown list, copying a collected one first. */
  add: (row: NewRow) => Promise<boolean>;
  /** Reads the setlist again. */
  reload: () => Promise<View | undefined>;
}

export function createSetlists(options: {
  item: () => ItemId;
  source: SetlistSource;
  /** The clock the player plays, whose times the view shows and edits write. */
  clock: () => Clock;
}) {
  const [view, setView] = createSignal<View>();
  const [mode, setMode] = createSignal<Mode>("view");
  // What edits are made on, which a read right after a write would not see yet.
  let latest: View | undefined;
  let editing: Mode = "view";
  /** The new list `작성` began, until `편집` or `완료`. */
  let writing: { made: boolean } | undefined;
  let queue: Promise<unknown> = Promise.resolve();

  function show(found: View) {
    latest = found;
    setView(found);
  }

  function enter(next: Mode) {
    editing = next;
    setMode(next);
  }

  createEffect(
    () => ({ item: options.item(), on: options.clock().on, length: options.clock().length }),
    ({ item, on, length }) => {
      let current = true;
      latest = undefined;
      setView(undefined);
      enter("view");
      options.source.view(item, { on, length }).then(
        (found) => {
          if (current) show(found);
        },
        (error: unknown) => {
          if (current)
            toast.error("세트리스트를 불러오지 못했어요.", { description: String(error) });
        },
      );
      return () => {
        current = false;
      };
    },
  );

  // Leaving the page while editing drops a list left empty, as `완료` would.
  onCleanup(() => {
    if (editing === "edit") void apply({ kind: "done" });
  });

  async function load() {
    try {
      const found = await options.source.view(options.item(), options.clock());
      show(found);
      return found;
    } catch (error) {
      toast.error("세트리스트를 불러오지 못했어요.", { description: String(error) });
      return undefined;
    }
  }

  /** Runs after the edits on their way, so each names the revision the last one left. */
  function queued<T>(task: () => Promise<T>) {
    const run = queue.then(task);
    queue = run;
    return run;
  }

  /**
   * `edit` may be built from the view it applies to. `saved` runs before the next edit is built.
   */
  function apply(edit: Edit | ((now: View) => Edit), saved?: () => void) {
    return queued(async () => {
      if (!latest) return false;
      try {
        const made = typeof edit === "function" ? edit(latest) : edit;
        show(await options.source.edit(options.item(), latest.revision, made, options.clock()));
        saved?.();
        return true;
      } catch (error) {
        if (String(error) === CHANGED) {
          await load();
          toast.error("세트리스트가 바뀌어 다시 불러왔어요.");
        } else toast.error("세트리스트를 저장하지 못했어요.", { description: String(error) });
        return false;
      }
    });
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
    edit() {
      writing = undefined;
      enter("edit");
    },
    write() {
      writing = { made: false };
      enter("write");
    },
    finish() {
      const fresh = editing === "write";
      writing = undefined;
      enter("view");
      if (!fresh) void apply({ kind: "done" });
    },
    apply: (edit) => apply(edit),
    add(row) {
      // Rows of a new list start it until one is saved, and then join the list it made.
      const own = writing;
      const starts = () => own !== undefined && !own.made;
      return apply(
        (now) => ({ kind: "add", from: starts() ? null : now.shown, row }),
        () => {
          if (!own || own.made) return;
          own.made = true;
          if (writing === own) enter("edit");
        },
      );
    },
    reload: () => queued(load),
  };
  return setlists;
}

type Mode = "view" | "edit" | "write";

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
