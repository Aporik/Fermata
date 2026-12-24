import { toast } from "@ui-sdk/solid/toast";
import {
  createEffect,
  createMemo,
  createSignal,
  flush,
  For,
  onSettled,
  Show,
  useContext,
} from "solid-js";
import type { ItemId, Range as RangeDto, SummarySentence, Topic } from "../../desktop/bindings";
import { Transcripts as Jobs } from "../../downloads/transcripts";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Segmented } from "../../ui/components/segmented";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { focusNext } from "../setlists/focus-next";
import { SongAddBar, SongEditLine, rowId } from "../setlists/setlist-editor";
import type { Playback, Setlists } from "../setlists/setlists";
import { SongLine, type BarSongs } from "../setlists/song-line";
import { queryWords } from "../transcripts/find";
import { Finder, isField, SentenceAddBar } from "../transcripts/rows";
import type { Row } from "../transcripts/source";
import { playingRow, type Transcript } from "../transcripts/transcripts";
import { Evidence } from "./evidence";
import { Generate, Overview } from "./overview";
import { rowTops, slideHighlight, slideRows } from "./slide";
import { Sources } from "./sources";
import type { Talk } from "./talk";
import { TalkLine } from "./talk-line";
import {
  boundedRanges,
  boundedSegments,
  entryOf,
  filtered,
  find,
  hitRows,
  playingEntry,
  timeline,
  type Entry,
  type Filter,
} from "./timeline";
import styles from "./timeline.module.css";

/** Where a row lies, which outlasts its key when an edit replaces or hides it. */
function anchor(row: Row) {
  return row.start.at != null ? `at:${Math.round(row.start.at * 1000)}` : `row:${row.key}`;
}

/** A jump of the position larger than this, or any jump back, is a seek. */
const SEEK_SECONDS = 5;
/** A scroll this soon after the person's wheel, touch or keys is theirs. */
const INTENT_MS = 800;

const filters = [
  { value: "all", label: "전체" },
  { value: "songs", label: "노래" },
  { value: "talk", label: "잡담" },
] as const;

const RUNNING = new Set(["queued", "model", "preparing", "running"]);

/** The rows a search hit names, which the timeline opens on for this visit. */
export interface Reveal {
  /** Where the hit starts on the bar, or the first row when unknown. */
  at: number | undefined;
  joined: boolean;
}

/** One broadcast's songs and talk by time, which follow playback and seek on click. */
export function TimelineTab(props: {
  item: ItemId;
  setlists: Setlists;
  transcript: Transcript;
  talk: Talk;
  playback: Playback;
  songs: BarSongs;
  /** Where analysis heard the bar. */
  analyzed: RangeDto[];
  /** The page plays the saved item on its own bar, which summary times count. */
  itemClock: boolean;
  /** The page plays saved media, which Fermata transcribes. */
  saved: boolean;
  reveal: Reveal | undefined;
  /** The panel shows its tabs, which scrolling into view needs. */
  onScreen: boolean;
  /** Keeps an unfinished correction while fullscreen shows the chat in place of the tab. */
  keepMounted: boolean;
  /** Opens on `요약`. */
  overview: boolean;
  onSearch: (text: string) => void;
  /** Plays a sentence's saved rows. */
  onCitation: (sentence: SummarySentence) => void;
}) {
  const jobs = useContext(Jobs);
  const [filter, setFilter] = createSignal<Filter>("all");
  const [following, setFollowing] = createSignal(true);
  const [typing, setTyping] = createSignal(false);
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set());
  const [finding, setFinding] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [step, setStep] = createSignal(0);
  const [hit, setHit] = createSignal<ReadonlySet<string>>(new Set());
  const [evidence, setEvidence] = createSignal<{ sentence: SummarySentence; entry: string }>();
  const [topic, setTopic] = createSignal<{ label: string; step: number }>();
  const [correcting, setCorrecting] = createSignal<string>();
  const [adding, setAdding] = createSignal<"song" | "sentence">("song");
  const [bar, setBar] = createSignal<HTMLElement>();
  const [scroller, setScroller] = createSignal<HTMLElement>();
  /** The scroller, for handlers. Effects follow `scroller` to run once it mounts. */
  let list: HTMLElement | undefined;
  let entryList: HTMLElement | undefined;
  let intentAt = 0;
  /** The search hit to keep in view until the person scrolls or follows playback. */
  let pending: string | undefined;
  let previous: number | undefined;

  const view = () => props.transcript.view();
  const job = () => {
    const found = props.transcript.job();
    return found && RUNNING.has(found.stage.state) ? found : undefined;
  };
  const songEditing = () => props.setlists.editing();
  const rowEditing = () => props.transcript.editing() && props.transcript.editable();
  const editing = () => songEditing() || rowEditing();
  const rows = createMemo(() => {
    const all = view()?.rows ?? [];
    return rowEditing() ? all : all.filter((row) => row.kind !== "hidden");
  });
  const entries = createMemo(() =>
    timeline({
      songs: songEditing()
        ? props.setlists.rows()
        : props.setlists.rows().filter((row) => !row.removed),
      tracks: props.songs.tracks,
      talk: props.itemClock ? boundedSegments(props.talk.view()?.segments ?? []) : [],
      rows: rows(),
      analyzed: boundedRanges(props.analyzed),
    }),
  );
  const shown = createMemo(() => filtered(entries(), filter()));
  const current = createMemo(() =>
    playingEntry(entries(), props.songs.tracks, props.playback.position()),
  );
  const currentRow = createMemo(
    () =>
      playingRow(
        rows().filter((row) => row.kind !== "hidden"),
        props.playback.position(),
      )?.key,
  );
  /**
   * Opened by hand, or holding a search hit. Rows keep their entry open when an edit, a rerun or a
   * summary regroups them.
   */
  const open = createMemo(() => {
    const marks = expanded();
    const found = hit();
    const keys = new Set<string>();
    for (const entry of entries()) {
      const rows = "rows" in entry ? entry.rows : [];
      if (marks.has(entry.key) || rows.some((row) => marks.has(anchor(row)) || found.has(row.key)))
        keys.add(entry.key);
    }
    return keys;
  });
  const words = createMemo(() => (finding() ? queryWords(query()) : []));
  const results = createMemo(() => find(shown(), words()));
  const shownStep = () => Math.min(step(), Math.max(results().length - 1, 0));
  const canTranscribe = () => props.saved && !!jobs && !view()?.generated && rows().length === 0;
  const loading = () => props.setlists.view() === undefined && view() === undefined;
  const empty = () =>
    !loading() && entries().length === 0 && !props.talk.view()?.overview && !editing();

  function follow(on: boolean) {
    // The scroll that follows is the tab's own.
    if (on) intentAt = 0;
    pending = undefined;
    setFollowing(on);
  }

  /** Scrolls to what `selector` names once the writes before it have rendered. */
  function reveal(selector: string) {
    queueMicrotask(() => {
      flush();
      list?.querySelector(selector)?.scrollIntoView({ block: "center" });
    });
  }

  function expand(keys: (string | undefined)[], open = true) {
    const all = entries();
    setExpanded((now) => {
      const next = new Set(now);
      for (const key of keys) {
        const entry = all.find((found) => found.key === key);
        if (!entry) continue;
        const marks = [entry.key, ...("rows" in entry ? entry.rows.map(anchor) : [])];
        for (const mark of marks) {
          if (open) next.add(mark);
          else next.delete(mark);
        }
      }
      return next;
    });
  }

  /** Closing an entry lets go of the search hits it holds. */
  function dismiss(entry: Entry) {
    if (!("rows" in entry)) return;
    const keys = new Set(entry.rows.map((row) => row.key));
    setHit((now) => new Set([...now].filter((key) => !keys.has(key))));
  }

  function seek(seconds: number) {
    follow(true);
    props.playback.seek(seconds);
  }

  // Keeps what plays in view: its row in an opened entry, else the entry, also when a rerun or
  // an edit replaces the rows, or the tab opens again.
  createEffect(
    () => ({
      entry: current(),
      row: currentRow(),
      on: following() && !typing() && !editing() && !evidence(),
      open: open(),
      list: scroller(),
      shown: shown(),
      onScreen: props.onScreen,
    }),
    ({ entry, row, on, open, list: shownList }) => {
      if (!on || !entry) return;
      const selector =
        row && open.has(entry)
          ? `[data-key="${CSS.escape(row)}"]`
          : `[data-entry="${CSS.escape(entry)}"]`;
      shownList?.querySelector(selector)?.scrollIntoView({ block: "center" });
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
      tops: songEditing() && entryList ? rowTops(entryList) : undefined,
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

  // Search and Downloads open on their rows once, for this visit.
  let revealed = false;
  createEffect(
    () => ({ rows: rows(), ask: props.reveal }),
    ({ rows: found, ask }) => {
      if (revealed || !ask || found.length === 0) return;
      revealed = true;
      const first = found.find((row) => row.start.at != null && row.kind !== "skipped");
      const keys =
        ask.at === undefined ? (first ? [first.key] : []) : hitRows(found, ask.at, ask.joined);
      if (keys.length === 0) return;
      follow(false);
      setFilter("all");
      pending = `[data-key="${CSS.escape(keys[0] ?? "")}"]`;
      setHit(new Set(keys));
    },
  );

  // Talk segments and songs can arrive after the rows and regroup them, so the hit stays in view
  // until the person scrolls.
  createEffect(
    () => ({ shown: shown(), keys: hit() }),
    () => {
      if (pending) reveal(pending);
    },
  );

  onSettled(() => {
    if (!props.overview) return;
    follow(false);
    list?.scrollTo({ top: 0 });
  });

  async function transcribe() {
    if (!jobs) return;
    try {
      await jobs.transcribe(props.item);
      // An earlier run's result counts as new once this one ends.
      await props.transcript.poll();
    } catch {
      toast.error("스크립트 생성을 시작하지 못했어요.");
    }
  }

  function goTo(index: number) {
    const found = results();
    if (found.length === 0) return;
    const next = (index + found.length) % found.length;
    setStep(next);
    follow(false);
    const target = found[next];
    if (!target) return;
    if (target.row) {
      expand([target.entry]);
      reveal(`[data-key="${CSS.escape(target.row)}"]`);
    } else reveal(`[data-entry="${CSS.escape(target.entry)}"]`);
  }

  function search(value: string) {
    setQuery(value);
    flush();
    // Starts from the first match at or after what plays.
    const at = props.playback.position();
    const ahead = new Set(
      entries().flatMap((entry) => ("end" in entry && entry.end > at ? [entry.key] : [])),
    );
    const index = results().findIndex((found) => ahead.has(found.entry));
    setStep(0);
    goTo(index < 0 ? 0 : index);
  }

  function closeFind() {
    setFinding(false);
    setQuery("");
    focusNext("#timeline-find");
  }

  function showTopic(chosen: Topic) {
    const last = topic();
    const next = last?.label === chosen.label ? last.step + 1 : 0;
    setTopic({ label: chosen.label, step: next });
    const id = chosen.segments[next % chosen.segments.length];
    const entry = entries().find((found) => found.kind === "talk" && found.segment.id === id);
    if (entry?.kind !== "talk") return;
    if (filter() === "songs") setFilter("all");
    seek(entry.start);
    reveal(`[data-entry="${CSS.escape(entry.key)}"]`);
  }

  function startEditing() {
    if (props.setlists.view()) {
      if (props.setlists.rows().length > 0) props.setlists.edit();
      else props.setlists.write();
    }
    if (props.transcript.editable()) props.transcript.setEditing(true);
    const sentence = filter() === "talk" && props.transcript.editable();
    add(sentence || !props.setlists.view() ? "sentence" : "song");
  }

  /** Adds this kind next, and shows it where the filter would hide what it adds. */
  function add(kind: "song" | "sentence") {
    setAdding(kind);
    if (filter() === (kind === "song" ? "talk" : "songs")) setFilter("all");
    focusNext(kind === "sentence" ? "#transcript-add input" : "#setlist-add input");
  }

  function finishEditing() {
    if (props.setlists.editing()) props.setlists.finish();
    props.transcript.setEditing(false);
    setCorrecting(undefined);
    focusNext("#timeline-edit");
  }

  async function addSentence(at: number, text: string) {
    const added = await props.transcript.apply({ kind: "add", at, text });
    if (!added) return false;
    flush();
    const row = rows().find(
      (found) =>
        found.kind === "added" && found.start.at !== null && Math.abs(found.start.at - at) < 0.01,
    );
    if (row) {
      expand([entryOf(entries(), row.key)]);
      reveal(`[data-key="${CSS.escape(row.key)}"]`);
    }
    return true;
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
      <Show
        when={evidence()}
        fallback={
          <>
            <div class={styles.filter}>
              <Segmented
                label="보기"
                value={filter()}
                options={[...filters]}
                onChange={setFilter}
              />
            </div>
            <Show when={!loading()} fallback={<Skeleton />}>
              <Show when={filter() !== "songs"}>
                <Overview
                  talk={props.talk}
                  transcribing={job()}
                  topic={topic()?.label}
                  onTopic={showTopic}
                />
              </Show>
              <Show
                when={!empty()}
                fallback={
                  <Empty
                    icon="talk"
                    title="타임라인이 비어 있어요"
                    action={
                      <Show when={canTranscribe() && !job()}>
                        <Button variant="primary" onClick={() => void transcribe()}>
                          스크립트 생성
                        </Button>
                      </Show>
                    }
                  />
                }
              >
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
                          get songEditing() {
                            return songEditing();
                          },
                          get rowEditing() {
                            return rowEditing();
                          },
                          get correcting() {
                            return correcting();
                          },
                          onCorrect: setCorrecting,
                          onSearch: props.onSearch,
                        }}
                        talk={{
                          get playingRow() {
                            return currentRow();
                          },
                          get expanded() {
                            return open().has(entry().key);
                          },
                          onExpand: (open) => {
                            if (!open) dismiss(entry());
                            expand([entry().key], open);
                          },
                          get words() {
                            return words();
                          },
                          get found() {
                            return foundIn(entry().key, results()[shownStep()]);
                          },
                          get hit() {
                            return hit();
                          },
                          onSeek: seek,
                          onSentence: (sentence) => {
                            setEvidence({ sentence, entry: entry().key });
                            props.onCitation(sentence);
                          },
                          onEdit: (edit) => void props.transcript.apply(edit),
                        }}
                      />
                    )}
                  </For>
                </ol>
              </Show>
            </Show>
            <Show
              when={
                !following() &&
                shown().some((entry) => entry.key === current()) &&
                !finding() &&
                !editing()
              }
            >
              <div class={styles.back}>
                <Button
                  variant="glass"
                  size="sm"
                  icon="position"
                  // Following scrolls to the playing row, or its entry while closed.
                  onClick={() => follow(true)}
                >
                  현재 재생 위치로
                </Button>
              </div>
            </Show>
            <SidePanelActions wide={finding() || editing()} ref={setBar}>
              <Show
                when={!finding()}
                fallback={
                  <Finder
                    id="timeline-query"
                    label="타임라인에서 검색"
                    query={query()}
                    count={results().length}
                    step={shownStep()}
                    onQuery={search}
                    onStep={(by) => goTo(shownStep() + by)}
                    onClose={closeFind}
                  />
                }
              >
                <Show
                  when={!editing()}
                  fallback={
                    <>
                      <Show when={songEditing() && rowEditing()}>
                        <IconButton
                          icon={adding() === "song" ? "music" : "captions"}
                          label={adding() === "song" ? "문장 추가로 바꾸기" : "곡 추가로 바꾸기"}
                          variant="glass"
                          size="lg"
                          onClick={() => add(adding() === "song" ? "sentence" : "song")}
                        />
                      </Show>
                      <Show
                        when={songEditing() && (adding() === "song" || !rowEditing())}
                        fallback={
                          <SentenceAddBar
                            position={props.playback.position}
                            onTyping={setTyping}
                            onAdd={addSentence}
                          />
                        }
                      >
                        <SongAddBar
                          setlists={props.setlists}
                          playback={props.playback}
                          anchor={bar()}
                        />
                      </Show>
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
                  <Generate
                    talk={props.talk}
                    canTranscribe={canTranscribe() && !job() && !empty()}
                    onTranscribe={() => void transcribe()}
                  />
                  <Show when={entries().length > 0}>
                    <IconButton
                      id="timeline-find"
                      icon="search"
                      label="검색"
                      variant="glass"
                      size="lg"
                      onClick={() => {
                        setFinding(true);
                        focusNext("#timeline-query input");
                      }}
                    />
                  </Show>
                  <Sources
                    setlists={props.setlists}
                    transcript={props.transcript}
                    playback={props.playback}
                    canGenerate={props.saved && !!jobs}
                    generating={job() !== undefined}
                    onGenerate={() => void transcribe()}
                    onWrite={() => {
                      props.setlists.write();
                      add("song");
                    }}
                    anchor={bar()}
                  />
                  <Show when={props.setlists.view() || props.transcript.editable()}>
                    <Button
                      id="timeline-edit"
                      variant="glass"
                      size="lg"
                      icon="edit"
                      onClick={startEditing}
                    >
                      편집
                    </Button>
                  </Show>
                </Show>
              </Show>
            </SidePanelActions>
          </>
        }
      >
        {(shownEvidence) => (
          <Evidence
            sentence={shownEvidence().sentence}
            stale={props.talk.view()?.stale ?? false}
            onPlay={() => props.onCitation(shownEvidence().sentence)}
            onClose={() => {
              const entry = shownEvidence().entry;
              setEvidence(undefined);
              reveal(`[data-entry="${CSS.escape(entry)}"]`);
            }}
          />
        )}
      </Show>
    </SidePanelTab>
  );
}

/** What find's step marks in an entry: its heading and paragraph, or a row of it. */
function foundIn(entry: string, step: { entry: string; row: string | undefined } | undefined) {
  return step?.entry === entry ? { row: step.row } : undefined;
}

function EntryLine(props: {
  entry: Entry;
  current: boolean;
  timeline: {
    setlists: Setlists;
    playback: Playback;
    songs: BarSongs;
    songEditing: boolean;
    rowEditing: boolean;
    correcting: string | undefined;
    onCorrect: (row: string | undefined) => void;
    onSearch: (text: string) => void;
  };
  talk: Omit<Parameters<typeof TalkLine>[0], "entry" | "current" | "editing" | "playing">;
}) {
  const song = () => (props.entry.kind === "song" ? props.entry : undefined);
  const talk = () => (props.entry.kind === "song" ? undefined : props.entry);
  return (
    <>
      <Show when={song()}>
        {(found) => (
          <Show
            when={props.timeline.songEditing ? found().row : undefined}
            fallback={
              <SongLine
                row={found().row}
                track={found().track}
                at={found().at}
                current={props.current}
                entry={found().key}
                songs={props.timeline.songs}
                onSeek={(seconds) => props.talk.onSeek(seconds)}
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
      <Show when={talk()}>
        {(found) => (
          <TalkLine
            entry={found()}
            current={props.current}
            playing={props.timeline.songs.playing}
            editing={props.timeline.rowEditing}
            playingRow={props.talk.playingRow}
            expanded={props.talk.expanded}
            onExpand={props.talk.onExpand}
            words={props.talk.words}
            found={props.talk.found}
            hit={props.talk.hit}
            onSeek={props.talk.onSeek}
            onSentence={props.talk.onSentence}
            onEdit={props.talk.onEdit}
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
