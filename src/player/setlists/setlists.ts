import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import type {
  Choice,
  Failure,
  ItemId,
  Manual,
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
import { toastError } from "../../ui/components/error-text";

export type Row = Row_Serialize;
type NewRow = NewRow_Deserialize;

/** How often a check by hand is looked at until it ends. */
const POLL_MS = 1000;

/** What a failed check by hand says, by why it failed. */
const failures: Record<Failure, string | undefined> = {
  unavailable: "영상을 볼 수 없어요.",
  signInRequired: "YouTube에 로그인하면 다시 확인해요.",
  notEntitled: "멤버십에 가입한 계정이 필요해요.",
  limited: "요청이 많아 잠시 후 다시 확인해요.",
  notReady: undefined,
  outdated: undefined,
  unsupported: "YouTube 영상이 아니에요.",
  other: undefined,
};

function failureText(state: Extract<Manual, { state: "failed" }>) {
  return failures[state.failure] ?? (state.retrying ? "잠시 후 다시 확인해요." : undefined);
}

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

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
  /** The last read failed, so no view comes until another succeeds. */
  unreadable: () => boolean;
  /** The item is tagged as singing or has a list. */
  visible: () => boolean;
  /** The shown list's rows by start, removed ones included. A new list starts with none. */
  rows: () => Row[];
  editing: () => boolean;
  /** Counts the saved edits. It changes together with the rows an edit changed. */
  edits: () => number;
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
  /** Turns the `singing` tag on or off. `false` when it failed, which a toast says. */
  setSinging: (on: boolean) => Promise<boolean>;
  /** Checks the sources now, then reads the setlist again. A toast says when that failed. */
  refresh: () => Promise<void>;
  /** A check by hand is on its way. */
  refreshing: () => boolean;
}

export function createSetlists(options: {
  item: () => ItemId;
  source: SetlistSource;
  /** The clock the player plays, whose times the view shows and edits write. */
  clock: () => Clock;
}) {
  const [view, setView] = createSignal<View>();
  const [unreadable, setUnreadable] = createSignal(false);
  const [mode, setMode] = createSignal<Mode>("view");
  const [edits, setEdits] = createSignal(0);
  const [refreshing, setRefreshing] = createSignal(false);
  /** Changes with the item and when the page closes, so a check by hand stops being followed. */
  let generation = 0;
  let shownItem: ItemId | undefined;
  // What edits are made on, which a read right after a write would not see yet.
  let latest: View | undefined;
  let editing: Mode = "view";
  /** The new list `작성` began, until `편집` or `완료`. */
  let writing: { made: boolean } | undefined;
  let queue: Promise<unknown> = Promise.resolve();

  function show(found: View) {
    latest = found;
    setUnreadable(false);
    setView(found);
  }

  function enter(next: Mode) {
    editing = next;
    setMode(next);
  }

  createEffect(
    () => ({ item: options.item(), clock: options.clock() }),
    ({ item, clock }) => {
      let current = true;
      latest = undefined;
      // Another clock of the same item keeps following, and the check reads the list again.
      if (item !== shownItem) {
        shownItem = item;
        generation += 1;
        setRefreshing(false);
      }
      setView(undefined);
      setUnreadable(false);
      enter("view");
      options.source.view(item, clock).then(
        (found) => {
          if (current) show(found);
        },
        (error: unknown) => {
          if (!current) return;
          setUnreadable(true);
          toastError("세트리스트를 불러오지 못했어요.", error);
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
    // A check by hand still on its way is no longer followed.
    generation += 1;
  });

  async function load() {
    try {
      const found = await options.source.view(options.item(), options.clock());
      show(found);
      return found;
    } catch (error) {
      toastError("세트리스트를 불러오지 못했어요.", error);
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
        setEdits((count) => count + 1);
        saved?.();
        return true;
      } catch (error) {
        if (String(error) === CHANGED) {
          await load();
          toast.error("세트리스트가 바뀌어 다시 불러왔어요.");
        } else toastError("세트리스트를 저장하지 못했어요.", error);
        return false;
      }
    });
  }

  /** Follows a check by hand of the shown item until it ends, then shows what it found. */
  async function refresh() {
    if (refreshing()) return;
    const item = options.item();
    const asked = generation;
    const followed = () => asked === generation;
    setRefreshing(true);
    try {
      let state = await options.source.refresh(item);
      while (state.state === "waiting" && followed()) {
        await pause(POLL_MS);
        if (followed()) state = await options.source.check(item);
      }
      if (!followed()) return;
      if (state.state === "failed") {
        toast.error("세트리스트를 확인하지 못했어요.", { description: failureText(state) });
        return;
      }
      const found = await queued(load);
      if (followed() && found?.candidates.length === 0) toast("찾은 세트리스트가 없어요.");
    } catch (error) {
      if (followed()) toastError("세트리스트를 확인하지 못했어요.", error);
    } finally {
      if (followed()) setRefreshing(false);
    }
  }

  const setlists: Setlists = {
    source: options.source,
    view,
    unreadable,
    visible: createMemo(() => {
      const found = view();
      return found !== undefined && (found.singing || found.candidates.length > 0);
    }),
    rows: createMemo(() => (mode() === "write" ? [] : (view()?.rows ?? []))),
    editing: () => mode() !== "view",
    edits,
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
    setSinging: (on) => apply({ kind: "singing", on }),
    refresh,
    refreshing,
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
