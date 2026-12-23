import { Textarea } from "@ui-sdk/solid/textarea";
import { createSignal, flush, For, onSettled, Show } from "solid-js";
import { Button } from "../ui/components/button";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { SidePanelActions } from "../ui/layout/side-panel";
import styles from "./notes.module.css";
import { TimedText } from "./timed-text";

/** One plain text per item. Its times seek while nobody is writing. */
export function Notes(props: {
  text: string;
  /** Where playback is, in the item's clock, or `undefined` while its times lead nowhere. */
  position: number | undefined;
  onChange: (text: string) => void;
  /** Writing paused, so what was written can be saved now. */
  onDone: () => void;
  onSeek: (seconds: number) => void;
  /** Shows the notes, which the shortcut also writes into while they are out of sight. */
  onReveal: () => void;
}) {
  const [writing, setWriting] = createSignal(false);
  let input: HTMLTextAreaElement | undefined;

  function write(caret: number) {
    setWriting(true);
    flush();
    input?.focus();
    input?.setSelectionRange(caret, caret);
    // Out of sight, as in fullscreen, the field takes no focus, and no blur would end the writing.
    if (document.activeElement !== input) setWriting(false);
  }

  /** Goes where the caret is, apart from a word before it, or on a line of its own at the end. */
  function insertTime() {
    const position = props.position;
    if (position === undefined) return;
    props.onReveal();
    const time = `${formatClock(position)} `;
    const at = writing() ? (input?.selectionStart ?? props.text.length) : props.text.length;
    const before = props.text.slice(0, at);
    const gap = !before || /\s$/.test(before) ? "" : writing() ? " " : "\n";
    props.onChange(before + gap + time + props.text.slice(at));
    write(at + gap.length + time.length);
  }

  onSettled(() => {
    const press = (event: KeyboardEvent) => {
      if (event.code !== "Semicolon" || !event.ctrlKey || event.altKey) return;
      const field = (event.target as Element).closest("input, textarea, [role='dialog']");
      if (field && field !== input) return;
      event.preventDefault();
      insertTime();
    };
    addEventListener("keydown", press);
    return () => removeEventListener("keydown", press);
  });

  return (
    <div
      class={styles.notes}
      onKeyDown={(event) => {
        if (event.key === "Escape" && writing()) input?.blur();
      }}
    >
      <Show
        when={writing() || !props.text}
        fallback={
          <div
            class={styles.text}
            role="group"
            aria-label="메모"
            aria-keyshortcuts="Enter"
            tabindex="0"
            onKeyDown={(event) => {
              // A focused time keeps the key.
              if (event.key !== "Enter" || event.target !== event.currentTarget) return;
              event.preventDefault();
              write(props.text.length);
            }}
            onClick={(event) => {
              if (!(event.target as Element).closest("button") && getSelection()?.isCollapsed)
                write(props.text.length);
            }}
          >
            <For each={props.text.split("\n")}>
              {(line) => (
                <p>
                  <TimedText
                    text={line}
                    disabled={props.position === undefined}
                    onSeek={props.onSeek}
                  />
                </p>
              )}
            </For>
          </div>
        }
      >
        <Textarea
          ref={(element: HTMLTextAreaElement) => (input = element)}
          class={styles.input}
          aria-label="메모"
          placeholder="메모"
          autoResize
          value={props.text}
          onValueChange={(value) => props.onChange(value)}
          onFocus={() => setWriting(true)}
          onBlur={() => {
            setWriting(false);
            props.onDone();
          }}
        />
      </Show>
      <SidePanelActions>
        <Tooltip
          label="재생 위치 넣기"
          keys="Ctrl ;"
          render={(trigger) => (
            <Button
              {...trigger}
              variant="glass"
              icon="waiting"
              aria-label="재생 위치 넣기"
              disabled={props.position === undefined}
              // Keeps the caret where the time should go.
              onMouseDown={(event) => event.preventDefault()}
              onClick={insertTime}
            >
              {formatClock(props.position ?? 0)}
            </Button>
          )}
        />
      </SidePanelActions>
    </div>
  );
}
