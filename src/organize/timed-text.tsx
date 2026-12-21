import { For, Show } from "solid-js";
import { formatClock, parseClock } from "../ui/format";
import { TIME } from "./moments";
import styles from "./timed-text.module.css";

/** A line as written, with its times turned into buttons that seek in the item's clock. */
export function TimedText(props: {
  text: string;
  /** Seconds the item lasts. A later time stays text. */
  length?: number;
  onSeek: (seconds: number) => void;
  disabled?: boolean;
}) {
  const timeOf = (part: string) => {
    const seconds = parseClock(part);
    return seconds !== undefined && seconds <= (props.length ?? Infinity) ? seconds : undefined;
  };
  return (
    <For each={props.text.split(TIME)}>
      {(part) => (
        // `0:00` is a time too, so the check cannot rest on the number alone.
        <Show when={timeOf(part) !== undefined} fallback={part}>
          <button
            type="button"
            class={styles.time}
            disabled={props.disabled}
            aria-label={`${formatClock(timeOf(part) ?? 0)}로 이동`}
            onClick={() => props.onSeek(timeOf(part) ?? 0)}
          >
            {part}
          </button>
        </Show>
      )}
    </For>
  );
}
