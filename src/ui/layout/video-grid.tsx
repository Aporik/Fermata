import type { JSX } from "@solidjs/web";
import { For } from "solid-js";
import styles from "./video-grid.module.css";

/** Holds the places of videos while a first load runs. */
export function VideoGridSkeleton(props: { label: string; shape?: "card" | "short" }) {
  return (
    <div class={styles.container} role="status" aria-label={props.label}>
      <div class={styles.grid} data-shape={props.shape ?? "card"}>
        <For each={Array.from({ length: 8 })}>
          {() => (
            <div class={styles.skeleton}>
              <span />
              <span />
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

/** Holds one `li` per card. */
export function VideoGrid(props: {
  shape?: "card" | "short";
  /** Hides what does not fit into the first row. */
  oneRow?: boolean;
  ref?: (element: HTMLUListElement) => void;
  children: JSX.Element;
}) {
  return (
    <div class={styles.container}>
      <ul
        ref={props.ref}
        class={styles.grid}
        data-shape={props.shape ?? "card"}
        data-one-row={props.oneRow ? "" : undefined}
      >
        {props.children}
      </ul>
    </div>
  );
}
