import styles from "./progress-ring.module.css";

/** How much of the ring turns while the amount of work is unknown. */
const TURNING = 28;

/** The `downloading` icon, whose circle fills as the download goes on. */
export function ProgressRing(props: {
  /** From 0 to 100, or `null` while the amount of work is unknown. */
  value: number | null;
}) {
  return (
    <svg class={styles.ring} width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
      <circle class={styles.track} cx="12" cy="12" r="9.6" />
      <circle
        class={styles.done}
        data-indeterminate={props.value === null ? "" : undefined}
        cx="12"
        cy="12"
        r="9.6"
        pathLength="100"
        stroke-dasharray={`${props.value ?? TURNING} 100`}
      />
      <path fill="currentColor" d="M13 12H16.4L12 16.6L7.6 12H11V7.4H13V12Z" />
    </svg>
  );
}
