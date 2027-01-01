import { Show } from "solid-js";
import { PlayingBars } from "../../ui/components/playing-bars";
import { formatClock } from "../../ui/format";
import type { Entry } from "./timeline";
import styles from "./timeline.module.css";

/** Analysed sound without singing. */
export function QuietLine(props: {
  entry: Extract<Entry, { kind: "quiet" }>;
  /** The entry plays now. */
  current: boolean;
  playing: boolean;
  onSeek: (seconds: number) => void;
}) {
  return (
    <li
      class={styles.entry}
      data-entry={props.entry.key}
      aria-current={props.current ? "true" : undefined}
    >
      <button
        type="button"
        class={styles.seek}
        data-highlight=""
        onClick={() => props.onSeek(props.entry.start)}
      >
        <span class={styles.time}>
          {formatClock(props.entry.start)}
          {" – "}
          {formatClock(props.entry.end)}
        </span>
        <span class={styles.talk}>잡담</span>
        <Show when={props.current}>
          <PlayingBars playing={props.playing} class={styles.bars} />
        </Show>
      </button>
    </li>
  );
}
