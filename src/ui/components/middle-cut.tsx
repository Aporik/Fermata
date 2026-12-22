import { createEffect, onSettled } from "solid-js";
import styles from "./middle-cut.module.css";

/** How much of the end always shows, such as `】part 08`. */
const KEPT = 8;

const characters = new Intl.Segmenter("ko", { granularity: "grapheme" });

function endOf(text: string) {
  const all = [...characters.segment(text)].map(({ segment }) => segment);
  return all.slice(-KEPT).join("").trimStart();
}

/** Marks the boxes whose whole text takes more lines than they have. */
function fit(boxes: readonly Element[]) {
  // Every box is measured without its cut before any changes, so the page is laid out once.
  for (const box of boxes) box.removeAttribute("data-cut");
  const cut = boxes.filter((box) => {
    // Tall scripts make a line a little higher, which is not another line.
    const line = box.clientHeight / Number(box.getAttribute("data-lines"));
    return box.scrollHeight - box.clientHeight > line / 2;
  });
  for (const box of cut) box.setAttribute("data-cut", "");
}

const sizes = new ResizeObserver((entries) => fit(entries.map(({ target }) => target)));

/**
 * Text that loses its middle where it does not fit, since the titles of a series only differ at
 * the end. A screen reader still gets all of it.
 */
export function MiddleCut(props: { text: string; lines: 1 | 2 }) {
  let box: HTMLElement | undefined;
  onSettled(() => {
    if (!box) return;
    const own = box;
    sizes.observe(own);
    return () => sizes.unobserve(own);
  });
  // Another text can take the same room.
  createEffect(
    () => props.text,
    () => {
      if (box) fit([box]);
    },
  );
  return (
    <span ref={(element) => (box = element)} class={styles.box} data-lines={props.lines}>
      <span class={styles.end} aria-hidden="true">
        …{endOf(props.text)}
      </span>
      {props.text}
    </span>
  );
}
