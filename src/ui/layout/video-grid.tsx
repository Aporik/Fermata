import type { JSX } from "@solidjs/web";
import styles from "./video-grid.module.css";

/** Holds one `li` per card. */
export function VideoGrid(props: { shape?: "card" | "short"; children: JSX.Element }) {
  return (
    <div class={styles.container}>
      <ul class={styles.grid} data-shape={props.shape ?? "card"}>
        {props.children}
      </ul>
    </div>
  );
}
