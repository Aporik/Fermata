import { For, Show } from "solid-js";
import { formatClock, parseClock } from "../../ui/format";
import styles from "./timed-text.module.css";

/** A text as written, with its times turned into buttons that move the player. */
export function TimedText(props: { text: string; onSeek: (seconds: number) => void }) {
  return (
    <For each={props.text.split(/(\d+(?::\d{2}){1,2})/)}>
      {(part) => (
        <Show when={parseClock(part) !== undefined} fallback={part}>
          <button
            type="button"
            class={styles.time}
            aria-label={`${formatClock(parseClock(part) ?? 0)}로 이동`}
            onClick={() => props.onSeek(parseClock(part) ?? 0)}
          >
            {part}
          </button>
        </Show>
      )}
    </For>
  );
}
