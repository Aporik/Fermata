import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { Range as RangeDto } from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Segmented } from "../../ui/components/segmented";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { focusNext } from "../setlists/focus-next";
import { SongAddBar, SongEditLine, rowId } from "../setlists/setlist-editor";
import type { Playback, Setlists } from "../setlists/setlists";
import { SongLine, type BarSongs } from "../setlists/song-line";
import { QuietLine } from "./quiet-line";
import { rowTops, slideHighlight, slideRows } from "./slide";
import { Sources } from "./sources";
import {
  boundedRanges,
  filtered,
  playingEntry,
  timeline,
  type Entry,
  type Filter,
} from "./timeline";
import styles from "./timeline.module.css";

/** A jump of the position larger than this, or any jump back, is a seek. */
const SEEK_SECONDS = 5;
/** A scroll this soon after the person's wheel, touch or keys is theirs. */
const INTENT_MS = 800;

const filters = [
  { value: "all", label: "전체" },
  { value: "songs", label: "노래" },
  { value: "talk", label: "잡담" },
] as const;

/** One broadcast's songs and talk by time, which follow playback and seek on click. */
export function TimelineTab(props: {
  setlists: Setlists;
  playback: Playback;
  songs: BarSongs;
  /** Where analysis heard the bar. */
  analyzed: RangeDto[];
  /** The panel shows its tabs, which scrolling into view needs. */
  onScreen: boolean;
  /** Keeps an unfinished correction while fullscreen shows the chat in place of the tab. */
  keepMounted: boolean;
  onSearch: (text: string) => void;
}) {
  const [filter, setFilter] = createSignal<Filter>("all");
  const [following, setFollowing] = createSignal(true);
  const [typing, setTyping] = createSignal(false);
  const [correcting, setCorrecting] = createSignal<string>();
  const [bar, setBar] = createSignal<HTMLElement>();
  const [scroller, setScroller] = createSignal<HTMLElement>();
  /** The scroller, for handlers. Effects follow `scroller` to run once it mounts. */
  let list: HTMLElement | undefined;
  let entryList: HTMLElement | undefined;
  let intentAt = 0;
  let previous: number | undefined;

  const editing = () => props.setlists.editing();
  const entries = createMemo(() =>
    timeline({
      songs: editing()
        ? props.setlists.rows()
        : props.setlists.rows().filter((row) => !row.removed),
      tracks: props.songs.tracks,
      analyzed: boundedRanges(props.analyzed),
    }),
  );
  const shown = createMemo(() => filtered(entries(), filter()));
  const current = createMemo(() =>
    playingEntry(entries(), props.songs.tracks, props.playback.position()),
  );
  const loading = () => props.setlists.view() === undefined && !props.setlists.unreadable();
  const empty = () => !loading() && entries().length === 0 && !editing();

  function follow(on: boolean) {
    // The scroll that follows is the tab's own.
    if (on) intentAt = 0;
    setFollowing(on);
  }

  function seek(seconds: number) {
    follow(true);
    props.playback.seek(seconds);
  }

  // Keeps what plays in view, also when an edit replaces the entries or the tab opens again.
  createEffect(
    () => ({
      entry: current(),
      on: following() && !typing() && !editing(),
      list: scroller(),
      shown: shown(),
      onScreen: props.onScreen,
    }),
    ({ entry, on, list: shownList }) => {
      if (!on || !entry) return;
      shownList
        ?.querySelector(`[data-entry="${CSS.escape(entry)}"]`)
        ?.scrollIntoView({ block: "center" });
    },
  );

  createEffect(
    () => current(),
    (now, before) => {
      if (list && now !== undefined && before !== undefined && now !== before)
        slideHighlight(list, before, now);
    },
  );

  // Rows slide only for an edit of the songs made here. The compute runs before the new rows render,
  // so it still finds the old places.
  createEffect(
    () => ({
      edits: props.setlists.edits(),
      entries: shown(),
      tops: editing() && entryList ? rowTops(entryList) : undefined,
    }),
    ({ edits, entries, tops }, before) => {
      if (!before || !tops || !entryList || edits === before.edits) return;
      slideRows(entryList, { entries: before.entries, tops }, entries);
    },
  );

  // A seek follows playback again.
  createEffect(
    () => props.playback.position(),
    (seconds) => {
      // 0 until the player reports where it starts, and that first report is no seek.
      if (previous === undefined && seconds === 0) return;
      const last = previous;
      previous = seconds;
      if (last !== undefined && (seconds < last - 1 || seconds > last + SEEK_SECONDS)) follow(true);
    },
  );

  function startEditing() {
    if (props.setlists.rows().length > 0) props.setlists.edit();
    else props.setlists.write();
    showAdding();
  }

  /** Shows songs where the filter would hide what the person adds. */
  function showAdding() {
    if (filter() === "talk") setFilter("all");
    focusNext("#setlist-add input");
  }

  function finishEditing() {
    props.setlists.finish();
    setCorrecting(undefined);
    focusNext("#timeline-edit");
  }

  function watchIntent(element: HTMLElement) {
    list = element;
    setScroller(element);
    const mark = () => (intentAt = Date.now());
    element.addEventListener("wheel", mark, { passive: true });
    element.addEventListener("touchmove", mark, { passive: true });
    element.addEventListener("pointerdown", (event) => {
      // The scrollbar belongs to the scroller itself.
      if (event.target === element) mark();
    });
    element.addEventListener("keydown", (event) => {
      if (isField(event.target)) return;
      if (["PageUp", "PageDown", "Home", "End", "ArrowUp", "ArrowDown", " "].includes(event.key))
        mark();
    });
  }

  return (
    <SidePanelTab
      value="timeline"
      keepMounted={props.keepMounted}
      ref={watchIntent}
      onScroll={() => {
        if (Date.now() - intentAt < INTENT_MS) follow(false);
      }}
    >
      <div class={styles.filter}>
        <Segmented label="보기" value={filter()} options={[...filters]} onChange={setFilter} />
      </div>
      <Show when={!loading()} fallback={<Skeleton />}>
        <Show when={!empty()} fallback={<Empty icon="talk" title="타임라인이 비어 있어요" />}>
          <ol
            ref={(element) => (entryList = element)}
            class={styles.entries}
            onFocusIn={(event) => setTyping(isField(event.target))}
            onFocusOut={() => setTyping(false)}
          >
            <For each={shown()} keyed={(entry) => entry.key}>
              {(entry) => (
                <EntryLine
                  entry={entry()}
                  current={current() === entry().key}
                  // Getters keep what reads one field from running for the others.
                  timeline={{
                    setlists: props.setlists,
                    playback: props.playback,
                    songs: props.songs,
                    get editing() {
                      return editing();
                    },
                    get correcting() {
                      return correcting();
                    },
                    onCorrect: setCorrecting,
                    onSeek: seek,
                    onSearch: props.onSearch,
                  }}
                />
              )}
            </For>
          </ol>
        </Show>
      </Show>
      <Show when={!following() && shown().some((entry) => entry.key === current()) && !editing()}>
        <div class={styles.back}>
          <Button variant="glass" size="sm" icon="position" onClick={() => follow(true)}>
            현재 재생 위치로
          </Button>
        </div>
      </Show>
      <SidePanelActions wide={editing()} ref={setBar}>
        <Show
          when={!editing()}
          fallback={
            <>
              <SongAddBar setlists={props.setlists} playback={props.playback} anchor={bar()} />
              <Button
                id="timeline-done"
                variant="glass"
                size="lg"
                icon="check"
                onClick={finishEditing}
              >
                완료
              </Button>
            </>
          }
        >
          <Sources
            setlists={props.setlists}
            playback={props.playback}
            onWrite={() => {
              props.setlists.write();
              showAdding();
            }}
            anchor={bar()}
          />
          <Show when={props.setlists.view()}>
            <Button id="timeline-edit" variant="glass" size="lg" icon="edit" onClick={startEditing}>
              편집
            </Button>
          </Show>
        </Show>
      </SidePanelActions>
    </SidePanelTab>
  );
}

function isField(target: EventTarget | null) {
  return target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement;
}

function EntryLine(props: {
  entry: Entry;
  current: boolean;
  timeline: {
    setlists: Setlists;
    playback: Playback;
    songs: BarSongs;
    editing: boolean;
    correcting: string | undefined;
    onCorrect: (row: string | undefined) => void;
    onSeek: (seconds: number) => void;
    onSearch: (text: string) => void;
  };
}) {
  const song = () => (props.entry.kind === "song" ? props.entry : undefined);
  const quiet = () => (props.entry.kind === "quiet" ? props.entry : undefined);
  return (
    <>
      <Show when={song()}>
        {(found) => (
          <Show
            when={props.timeline.editing ? found().row : undefined}
            fallback={
              <SongLine
                row={found().row}
                track={found().track}
                at={found().at}
                current={props.current}
                entry={found().key}
                songs={props.timeline.songs}
                onSeek={props.timeline.onSeek}
                onSearch={props.timeline.onSearch}
              />
            }
          >
            {(row) => (
              <SongEditLine
                row={row()}
                setlists={props.timeline.setlists}
                playback={props.timeline.playback}
                correcting={props.timeline.correcting === rowId(row())}
                onCorrect={(open) => props.timeline.onCorrect(open ? rowId(row()) : undefined)}
              />
            )}
          </Show>
        )}
      </Show>
      <Show when={quiet()}>
        {(found) => (
          <QuietLine
            entry={found()}
            current={props.current}
            playing={props.timeline.songs.playing}
            onSeek={props.timeline.onSeek}
          />
        )}
      </Show>
    </>
  );
}

/** Lines in the places the first read fills. */
function Skeleton() {
  return (
    <div class={styles.skeleton} role="status" aria-label="불러오는 중">
      <For each={[0, 1, 2, 3, 4]}>{() => <span />}</For>
    </div>
  );
}
