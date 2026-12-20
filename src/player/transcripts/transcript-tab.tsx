import { Textarea } from "@ui-sdk/solid/textarea";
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
import type { ItemId, TranscriptJob } from "../../desktop/bindings";
import { Transcripts as Jobs, generationProgress } from "../../downloads/transcripts";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { SearchField } from "../../ui/components/field";
import { Icon } from "../../ui/components/icon";
import { Popover, PopoverItem } from "../../ui/components/popover";
import { formatClock } from "../../ui/format";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { focusNext } from "../setlists/focus-next";
import type { Playback } from "../setlists/setlists";
import { matches, parts, queryWords, type Range } from "./find";
import type { Edit, Row } from "./source";
import { playingRow, shownTime, sourceLabel, startAt, type Transcript } from "./transcripts";
import styles from "./transcript-tab.module.css";

/** A jump of the position larger than this, or any jump back, is a seek. */
const SEEK_SECONDS = 5;
/** A scroll this soon after the person's wheel, touch or keys is theirs. */
const INTENT_MS = 800;
/** How often the tab looks at its run while it is open. */
const POLL_MS = 1000;

const running = new Set<TranscriptJob["stage"]["state"]>([
  "queued",
  "model",
  "preparing",
  "running",
]);

/** Fermata's transcript or the item's captions, which follow playback and find text. */
export function TranscriptTab(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  item: ItemId;
  transcript: Transcript;
  playback: Playback;
  playing: boolean;
  /** The page plays saved media, which Fermata transcribes. */
  saved: boolean;
}) {
  const jobs = useContext(Jobs);
  const [job, setJob] = createSignal<TranscriptJob>();
  const [following, setFollowing] = createSignal(true);
  const [typing, setTyping] = createSignal(false);
  const [finding, setFinding] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [step, setStep] = createSignal(0);
  const [bar, setBar] = createSignal<HTMLElement>();
  /** Mounted while the tab is open. */
  const [scroller, setScroller] = createSignal<HTMLElement>();
  let intentAt = 0;
  let previous: number | undefined;

  const view = () => props.transcript.view();
  const editing = () => props.transcript.editing() && props.transcript.editable();
  const rows = createMemo(() => {
    const all = view()?.rows ?? [];
    return editing() ? all : all.filter((row) => row.kind !== "hidden");
  });
  const current = createMemo(() => {
    const shown = rows().filter((row) => row.kind !== "hidden");
    return playingRow(shown, props.playback.position())?.key;
  });
  const active = () => {
    const state = job()?.stage.state;
    return state !== undefined && running.has(state);
  };

  const words = createMemo(() => (finding() ? queryWords(query()) : []));
  const found = createMemo(() => {
    const marked = new Map<string, Range[]>();
    if (words().length === 0) return marked;
    for (const row of rows()) {
      const ranges = matches(row.text, words());
      if (ranges) marked.set(row.key, ranges);
    }
    return marked;
  });
  const foundKeys = createMemo(() => [...found().keys()]);
  const shownStep = () => Math.min(step(), Math.max(foundKeys().length - 1, 0));

  function follow(on: boolean) {
    // The scroll that follows is the tab's own.
    if (on) intentAt = 0;
    setFollowing(on);
  }

  function reveal(key: string, list: HTMLElement | undefined) {
    list?.querySelector(`[data-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: "center" });
  }

  // Keeps the playing row in view, also when a rerun or an edit replaces the rows, or the tab
  // opens again.
  createEffect(
    () => ({ key: current(), on: following() && !typing(), rows: rows(), list: scroller() }),
    ({ key, on, list }) => {
      if (on && key) reveal(key, list);
    },
  );

  // A seek follows playback again.
  createEffect(
    () => props.playback.position(),
    (seconds) => {
      const last = previous;
      previous = seconds;
      if (last !== undefined && (seconds < last - 1 || seconds > last + SEEK_SECONDS)) follow(true);
    },
  );

  async function poll() {
    if (!jobs || !props.saved) return;
    const item = props.item;
    try {
      const mine = (await jobs.transcriptJobs()).find((found) => found.item === item);
      if (item !== props.item) return;
      const was = job()?.stage.state;
      setJob(mine);
      const now = mine?.stage.state;
      // Also a run that ended between two looks.
      if (was !== "done" && now === "done") void props.transcript.reload();
      if (was && running.has(was) && now === "failed") toast.error("스크립트를 만들지 못했어요.");
    } catch {
      // The next look tries again.
    }
  }

  onSettled(() => {
    void props.transcript.reload();
    void poll();
    const timer = setInterval(() => void poll(), POLL_MS);
    return () => clearInterval(timer);
  });

  async function generate() {
    if (!jobs) return;
    try {
      await jobs.transcribe(props.item);
      // An earlier run's result counts as new once this one ends.
      setJob(undefined);
      await poll();
    } catch {
      toast.error("스크립트 생성을 시작하지 못했어요.");
    }
  }

  function seek(row: Row) {
    const at = startAt(row);
    if (at === undefined) return;
    follow(true);
    props.playback.seek(at);
  }

  function goTo(index: number) {
    const keys = foundKeys();
    if (keys.length === 0) return;
    const next = (index + keys.length) % keys.length;
    setStep(next);
    follow(false);
    const key = keys[next];
    if (key) reveal(key, scroller());
  }

  function search(value: string) {
    setQuery(value);
    flush();
    // Starts from the first match at or after the playing row.
    const at = props.playback.position();
    const index = rows()
      .filter((row) => found().has(row.key))
      .findIndex((row) => (row.end.at ?? Infinity) > at);
    setStep(0);
    goTo(index < 0 ? 0 : index);
  }

  function closeFind() {
    setFinding(false);
    setQuery("");
    focusNext("#transcript-find");
  }

  function watchIntent(element: HTMLElement) {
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
      value={props.value}
      ref={watchIntent}
      onScroll={() => {
        if (Date.now() - intentAt < INTENT_MS) follow(false);
      }}
    >
      <Show
        when={rows().length > 0}
        fallback={
          <Empty
            icon="captions"
            title="스크립트가 없어요"
            action={
              <Show when={props.saved && !view()?.generated && jobs}>
                <Show
                  when={active() && job()}
                  fallback={
                    <Button variant="primary" onClick={() => void generate()}>
                      스크립트 생성
                    </Button>
                  }
                >
                  {(shown) => <div class={styles.progress}>{generationProgress(shown())}</div>}
                </Show>
              </Show>
            }
          >
            말한 내용을 시간별로 읽고 찾을 수 있어요.
          </Empty>
        }
      >
        <ol
          class={styles.lines}
          onFocusIn={(event) => setTyping(isField(event.target))}
          onFocusOut={() => setTyping(false)}
        >
          <For each={rows()} keyed={(row) => row.key}>
            {(row) => (
              <Show
                when={editing()}
                fallback={
                  <Line
                    row={row()}
                    current={current() === row().key}
                    playing={props.playing}
                    marks={found().get(row().key)}
                    found={finding() && foundKeys()[shownStep()] === row().key}
                    onSeek={() => seek(row())}
                  />
                }
              >
                <EditLine
                  row={row()}
                  current={current() === row().key}
                  onSeek={() => seek(row())}
                  onEdit={(edit) => void props.transcript.apply(edit)}
                />
              </Show>
            )}
          </For>
        </ol>
      </Show>
      <Show when={!following() && current() && !finding()}>
        <div class={styles.back}>
          <Button
            variant="glass"
            size="sm"
            icon="position"
            onClick={() => {
              follow(true);
              const key = current();
              if (key) reveal(key, scroller());
            }}
          >
            현재 재생 위치로
          </Button>
        </div>
      </Show>
      <Show when={view()?.sources.length}>
        <SidePanelActions wide={finding() || editing()} ref={setBar}>
          <Show
            when={!finding()}
            fallback={
              <Finder
                id="transcript-query"
                label="스크립트에서 찾기"
                query={query()}
                count={foundKeys().length}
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
                  <AddBar
                    position={props.playback.position}
                    onTyping={setTyping}
                    onAdd={(at, text) => props.transcript.apply({ kind: "add", at, text })}
                  />
                  <Button
                    id="transcript-done"
                    variant="glass"
                    size="lg"
                    icon="check"
                    onClick={() => {
                      props.transcript.setEditing(false);
                      focusNext("#transcript-edit");
                    }}
                  >
                    완료
                  </Button>
                </>
              }
            >
              <Show when={props.saved && jobs && (view()?.generated || rows().length > 0)}>
                <IconButton
                  icon={active() ? "loading" : "refresh"}
                  label={view()?.generated ? "다시 생성" : "스크립트 생성"}
                  variant="glass"
                  size="lg"
                  disabled={active()}
                  onClick={() => void generate()}
                />
              </Show>
              <Show when={rows().length > 0}>
                <IconButton
                  id="transcript-find"
                  icon="search"
                  label="찾기"
                  variant="glass"
                  size="lg"
                  onClick={() => {
                    setFinding(true);
                    focusNext("#transcript-query input");
                  }}
                />
              </Show>
              <Sources transcript={props.transcript} anchor={bar()} />
              <Show when={props.transcript.editable()}>
                <Button
                  id="transcript-edit"
                  variant="glass"
                  size="lg"
                  icon="edit"
                  onClick={() => {
                    props.transcript.setEditing(true);
                    focusNext("#transcript-add input");
                  }}
                >
                  편집
                </Button>
              </Show>
            </Show>
          </Show>
        </SidePanelActions>
      </Show>
    </SidePanelTab>
  );
}

function isField(target: EventTarget | null) {
  return target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement;
}

/** A row that moves the player to its time, when it has one there. */
function Line(props: {
  row: Row;
  current: boolean;
  playing: boolean;
  marks: Range[] | undefined;
  /** The match the find steps to. */
  found: boolean;
  onSeek: () => void;
}) {
  const skipped = () => props.row.kind === "skipped";
  return (
    <li data-key={props.row.key}>
      <button
        type="button"
        class={styles.line}
        data-dim={skipped() || startAt(props.row) === undefined ? "" : undefined}
        data-found={props.found ? "" : undefined}
        aria-current={props.current ? "true" : undefined}
        disabled={startAt(props.row) === undefined}
        onClick={() => props.onSeek()}
      >
        <Show
          when={!skipped()}
          fallback={
            <>
              <span class={styles.time}>{formatClock(shownTime(props.row))}</span>
              <SkippedText />
            </>
          }
        >
          <TimedText start={shownTime(props.row)} text={props.row.text} marks={props.marks} />
        </Show>
        <Show when={props.current}>
          <span class={styles.bars} data-playing={props.playing ? "" : undefined}>
            <i />
            <i />
            <i />
          </span>
        </Show>
      </button>
    </li>
  );
}

function SkippedText() {
  return (
    <span class={styles.skipped}>
      <Icon name="music" size={14} />
      노래
    </span>
  );
}

export function TimedText(props: {
  start: number | null;
  text: string;
  marks?: Range[];
  unavailable?: boolean;
}) {
  return (
    <>
      <span class={styles.time} data-unavailable={props.unavailable ? "" : undefined}>
        {props.start === null ? "" : formatClock(props.start)}
      </span>
      <span class={styles.text}>
        <Marked text={props.text} marks={props.marks} />
      </span>
    </>
  );
}

function Marked(props: { text: string; marks: Range[] | undefined }) {
  return (
    <Show when={props.marks} fallback={props.text}>
      {(marks) => (
        <For each={parts(props.text, marks())} keyed={false}>
          {(part) => (
            <Show when={part().marked} fallback={part().text}>
              <mark class={styles.mark}>{part().text}</mark>
            </Show>
          )}
        </For>
      )}
    </Show>
  );
}

/** A row of Fermata's transcript with its text in a field, which saves when it loses focus. */
function EditLine(props: {
  row: Row;
  current: boolean;
  onSeek: () => void;
  onEdit: (edit: Edit) => void;
}) {
  const kind = () => props.row.kind;
  const label = () => `${formatClock(shownTime(props.row))} 문장`;
  // Typing stays in the field until the saved text itself changes.
  const saved = createMemo(() => props.row.text);
  const [draft, setDraft] = createSignal(() => saved());

  function save(text: string) {
    const target = props.row.target;
    if (!target || text.trim() === props.row.text.trim()) return;
    props.onEdit({ kind: "text", target, text });
  }

  /** An action drops what was typed, which a later blur would otherwise save over it. */
  function act(edit: Edit) {
    setDraft(saved());
    props.onEdit(edit);
  }

  function restore() {
    const id = props.row.edit;
    if (id) act({ kind: "restore", id });
  }

  return (
    <li
      data-key={props.row.key}
      class={styles.edit}
      data-dim={kind() === "skipped" || startAt(props.row) === undefined ? "" : undefined}
      data-hidden={kind() === "hidden" ? "" : undefined}
      aria-current={props.current ? "true" : undefined}
    >
      <button
        type="button"
        class={styles.time}
        aria-label={`${formatClock(shownTime(props.row))}로 이동`}
        disabled={startAt(props.row) === undefined}
        onClick={() => props.onSeek()}
      >
        {formatClock(shownTime(props.row))}
      </button>
      <Show
        when={kind() !== "skipped" && kind() !== "hidden"}
        fallback={
          <Show when={kind() === "hidden"} fallback={<SkippedText />}>
            <span class={styles.text}>{props.row.text}</span>
          </Show>
        }
      >
        <Textarea
          class={styles.input}
          aria-label={label()}
          autoResize
          rows={1}
          value={draft()}
          onValueChange={(value: string) => setDraft(value)}
          onKeyDown={(event: KeyboardEvent) => {
            const field = event.currentTarget;
            if (!(field instanceof HTMLTextAreaElement)) return;
            if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
              event.preventDefault();
              field.blur();
            } else if (event.key === "Escape") {
              setDraft(props.row.text);
              flush();
              field.blur();
            }
          }}
          onBlur={() => save(draft())}
        />
      </Show>
      {/* Keeps the field focused, so a pending text edit does not race the button's own. */}
      <div class={styles.actions} onMouseDown={(event) => event.preventDefault()}>
        <Show when={kind() === "edited"}>
          <IconButton icon="reset" label="원래대로" size="sm" onClick={restore} />
        </Show>
        <Show when={kind() === "added"}>
          <IconButton icon="trash" label="삭제" size="sm" onClick={restore} />
        </Show>
        <Show when={kind() === "generated" || kind() === "edited"}>
          <IconButton
            icon="hide"
            label="숨기기"
            size="sm"
            onClick={() => {
              const target = props.row.target;
              if (target) act({ kind: "text", target, text: "" });
            }}
          />
        </Show>
        <Show when={kind() === "hidden"}>
          <IconButton icon="restore" label="되살리기" size="sm" onClick={restore} />
        </Show>
      </div>
    </li>
  );
}

/** Adds a row at the playhead. Its time follows the player until typing starts. */
function AddBar(props: {
  position: () => number;
  onTyping: (typing: boolean) => void;
  onAdd: (at: number, text: string) => Promise<boolean>;
}) {
  const [text, setText] = createSignal("");
  const [fixedAt, setFixedAt] = createSignal<number>();
  const at = () => fixedAt() ?? props.position();

  function clear() {
    setText("");
    setFixedAt(undefined);
  }

  async function add() {
    const typed = text().trim();
    if (!typed) return;
    const start = at();
    clear();
    await props.onAdd(start, typed);
  }

  return (
    <div id="transcript-add" class={styles.add}>
      <span class={styles.addTime}>{formatClock(at())}</span>
      <input
        aria-label="현재 위치에 문장 추가"
        placeholder="현재 위치에 추가"
        value={text()}
        onFocus={() => props.onTyping(true)}
        onBlur={() => props.onTyping(false)}
        onInput={(event) => {
          const value = event.currentTarget.value;
          if (value && fixedAt() === undefined) setFixedAt(at());
          if (!value) setFixedAt(undefined);
          setText(value);
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.isComposing) {
            event.preventDefault();
            void add();
          } else if (event.key === "Escape") clear();
        }}
      />
    </div>
  );
}

/** Finds text in the shown source and steps between the rows that hold it. */
export function Finder(props: {
  id: string;
  label: string;
  query: string;
  count: number;
  step: number;
  onQuery: (query: string) => void;
  onStep: (by: number) => void;
  onClose: () => void;
}) {
  let back = false;
  return (
    <div
      id={props.id}
      class={styles.find}
      ref={(element: HTMLElement) => {
        // Seen before the field submits, so Shift+Enter steps back.
        element.addEventListener(
          "keydown",
          (event) => {
            back = event.shiftKey;
            if (event.key === "Escape") props.onClose();
          },
          { capture: true },
        );
      }}
    >
      <SearchField
        label={props.label}
        placeholder="찾기"
        value={props.query}
        onInput={props.onQuery}
        onSubmit={() => props.onStep(back ? -1 : 1)}
      />
      <Show when={props.query.trim()}>
        <span class={styles.count}>
          {props.count > 0 ? `${props.step + 1}/${props.count}` : "0"}
        </span>
      </Show>
      <IconButton
        icon="arrowUp"
        label="이전 결과"
        variant="glass"
        size="lg"
        disabled={props.count === 0}
        onClick={() => props.onStep(-1)}
      />
      <IconButton
        icon="arrowDown"
        label="다음 결과"
        variant="glass"
        size="lg"
        disabled={props.count === 0}
        onClick={() => props.onStep(1)}
      />
      <IconButton
        icon="close"
        label="찾기 닫기"
        variant="glass"
        size="lg"
        onClick={props.onClose}
      />
    </div>
  );
}

/** Lists the item's sources and shows the one picked. */
function Sources(props: { transcript: Transcript; anchor?: Element }) {
  const options = () => props.transcript.view()?.sources ?? [];
  const shown = () => options().find((option) => option.key === props.transcript.view()?.shown);
  return (
    <Show when={shown()}>
      {(option) => (
        <Popover
          title="출처"
          side="top"
          align="end"
          anchor={props.anchor}
          trigger={(trigger) => (
            <Button
              {...trigger}
              variant="glass"
              size="lg"
              icon="captions"
              disabled={options().length < 2}
            >
              {sourceLabel(option())}
            </Button>
          )}
        >
          <For each={options()} keyed={(found) => found.key}>
            {(found) => (
              <PopoverItem
                label={sourceLabel(found())}
                checked={found().key === option().key}
                last
                onSelect={() => props.transcript.choose(found().key)}
              />
            )}
          </For>
        </Popover>
      )}
    </Show>
  );
}
