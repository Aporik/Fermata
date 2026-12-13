import { Textarea } from "@ui-sdk/solid/textarea";
import { createSignal, flush, For, onSettled, Show } from "solid-js";
import { Button } from "../../ui/components/button";
import { Tooltip } from "../../ui/components/tooltip";
import { formatClock } from "../../ui/format";
import type { Playback } from "./playback";
import styles from "./notes.module.css";
import { TimedText } from "./timed-text";
import panel from "./watch-panel.module.css";

/** One free text per video. Its times move the player while nobody is writing. */
export function Notes(props: {
  text: string;
  onChange: (text: string) => void;
  playback: Playback;
}) {
  const [writing, setWriting] = createSignal(false);
  let input: HTMLTextAreaElement | undefined;

  function write(caret: number) {
    setWriting(true);
    flush();
    input?.focus();
    input?.setSelectionRange(caret, caret);
  }

  /** Goes where the caret is, or on a line of its own at the end. */
  function insertTime() {
    const time = `${formatClock(props.playback.position())} `;
    const at = writing() ? (input?.selectionStart ?? props.text.length) : props.text.length;
    const before = props.text.slice(0, at);
    const gap = !writing() && before && !before.endsWith("\n") ? "\n" : "";
    props.onChange(before + gap + time + props.text.slice(at));
    write(at + gap.length + time.length);
  }

  onSettled(() => {
    const press = (event: KeyboardEvent) => {
      if (event.code !== "Semicolon" || !(event.ctrlKey || event.metaKey)) return;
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
          // Writing also starts from the keyboard, with the button below.
          <div
            class={styles.text}
            onClick={(event) => {
              if (!(event.target as Element).closest("button") && getSelection()?.isCollapsed)
                write(props.text.length);
            }}
          >
            <For each={props.text.split("\n")}>
              {(line) => (
                <p>
                  <TimedText text={line} onSeek={props.playback.seek} />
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
          placeholder="메모 입력..."
          autoResize
          value={props.text}
          onValueChange={(value) => props.onChange(value)}
          onFocus={() => setWriting(true)}
          onBlur={() => setWriting(false)}
        />
      </Show>
      <div class={panel.create}>
        <Tooltip
          label="재생 위치 넣기"
          keys="Ctrl ;"
          render={(trigger) => (
            <Button
              {...trigger}
              variant="glass"
              icon="waiting"
              aria-label="재생 위치 넣기"
              // Keeps the caret where the time should go.
              onMouseDown={(event) => event.preventDefault()}
              onClick={insertTime}
            >
              {formatClock(props.playback.position())}
            </Button>
          )}
        />
      </div>
    </div>
  );
}
