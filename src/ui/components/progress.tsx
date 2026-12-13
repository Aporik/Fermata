import {
  Progress as ProgressRoot,
  ProgressIndicator,
  ProgressLabel,
  ProgressTrack,
  ProgressValue,
} from "@ui-sdk/solid/progress";
import styles from "./progress.module.css";

export function Progress(props: {
  label: string;
  /** `null` while the amount of work is unknown. */
  value: number | null;
}) {
  return (
    <ProgressRoot class={styles.progress} value={props.value}>
      <ProgressLabel>{props.label}</ProgressLabel>
      <ProgressValue class={styles.value} />
      <ProgressTrack class={styles.track}>
        <ProgressIndicator class={styles.indicator} />
      </ProgressTrack>
    </ProgressRoot>
  );
}
