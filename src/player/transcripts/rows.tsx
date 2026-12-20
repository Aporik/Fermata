import { Textarea } from "@ui-sdk/solid/textarea";
import { createMemo, createSignal, flush, For, Show } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { SearchField } from "../../ui/components/field";
import { Icon } from "../../ui/components/icon";
import { formatClock } from "../../ui/format";
import { parts, type Range } from "./find";
import type { Edit, Row } from "./source";
import { shownTime, startAt } from "./transcripts";
import styles from "./rows.module.css";

export function isField(target: EventTarget | null) {
  return target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement;
}

/** A row that moves the player to its time, when it has one there. */
export function Line(props: {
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
export function EditLine(props: {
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
export function SentenceAddBar(props: {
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
