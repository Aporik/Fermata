import styles from "./playing-bars.module.css";

/** Marks the line that plays. Its three bars move while it plays, and rest while it is paused. */
export function PlayingBars(props: { playing?: boolean; class?: string }) {
  return (
    <span class={[styles.bars, props.class]} data-playing={props.playing ? "" : undefined}>
      <i />
      <i />
      <i />
    </span>
  );
}
