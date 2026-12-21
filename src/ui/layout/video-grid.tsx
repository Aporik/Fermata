import type { JSX } from "@solidjs/web";
import { For, onSettled } from "solid-js";
import { columnsOf, gridStep, isPlainKey } from "./grid-keys";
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

/** Moves the focus between the cards of a grid that renders all of them. */
function moveFocus(event: KeyboardEvent & { currentTarget: HTMLUListElement }) {
  const list = event.currentTarget;
  if (!(event.target instanceof HTMLElement) || !isPlainKey(event)) return;
  const cards = [...list.querySelectorAll<HTMLElement>("[data-card]")].filter((card) =>
    card.checkVisibility(),
  );
  const from = cards.indexOf(event.target);
  if (from < 0) return;
  const next = gridStep(event.key, from, columnsOf(list), cards.length);
  if (next === undefined) return;
  event.preventDefault();
  cards[next].focus({ preventScroll: true });
  cards[next].closest("li")?.scrollIntoView({ block: "nearest" });
}

/** Holds one `li` per card. The arrow keys, Home and End move between them. */
export function VideoGrid(props: {
  shape?: "card" | "short";
  ref?: (element: HTMLUListElement) => void;
  /** Replaces the keys, for a grid that renders only some of its cards. */
  onKeyDown?: (event: KeyboardEvent) => void;
  children: JSX.Element;
}) {
  return (
    <div class={styles.container}>
      <ul
        ref={props.ref}
        class={styles.grid}
        onKeyDown={props.onKeyDown ?? moveFocus}
        data-shape={props.shape ?? "card"}
      >
        {props.children}
      </ul>
    </div>
  );
}

/** Reports how many columns a `VideoGrid` in its place has, for lists that show whole rows. */
export function GridColumns(props: { onChange: (columns: number) => void }) {
  let grid!: HTMLUListElement;
  onSettled(() => {
    const read = () => props.onChange(columnsOf(grid));
    read();
    const sizes = new ResizeObserver(read);
    sizes.observe(grid);
    return () => sizes.disconnect();
  });
  return (
    <div class={styles.container} aria-hidden="true">
      <ul ref={(element) => (grid = element)} class={styles.grid} data-shape="card" />
    </div>
  );
}
