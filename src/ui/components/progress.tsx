import {
  Progress as ProgressRoot,
  ProgressIndicator,
  ProgressLabel,
  ProgressTrack,
  ProgressValue,
} from "@ui-sdk/solid/progress";
import { Show } from "solid-js";
import styles from "./progress.module.css";

export function Progress(props: {
  label: string;
  /** What follows the label and never shrinks, such as the time left. */
  note?: string;
  /** `null` while the amount of work is unknown. */
  value: number | null;
  /** The label already says the value. */
  labelled?: boolean;
}) {
  return (
    <ProgressRoot class={styles.progress} value={props.value}>
      <Show when={props.note} fallback={<ProgressLabel>{props.label}</ProgressLabel>}>
        {(note) => (
          <ProgressLabel class={styles.noted}>
            <span class={styles.label}>{props.label}</span>
            <span class={styles.note}> · {note()}</span>
          </ProgressLabel>
        )}
      </Show>
      <Show when={!props.labelled}>
        <ProgressValue class={styles.value} />
      </Show>
      <ProgressTrack class={styles.track}>
        <ProgressIndicator class={styles.indicator} />
      </ProgressTrack>
    </ProgressRoot>
  );
}
