import { For, Show } from "solid-js";
import { formatClock, parseClock } from "../ui/format";
import { TIME } from "./moments";
import styles from "./timed-text.module.css";

/** A line as written, with its times turned into buttons that seek in the item's clock. */
export function TimedText(props: {
  text: string;
  onSeek: (seconds: number) => void;
  disabled?: boolean;
}) {
  return (
    <For each={props.text.split(TIME)}>
      {(part) => (
        // `0:00` is a time too, so the check cannot rest on the number alone.
        <Show when={parseClock(part) !== undefined} fallback={part}>
          <button
            type="button"
            class={styles.time}
            disabled={props.disabled}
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
