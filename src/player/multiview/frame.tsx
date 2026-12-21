import type { JSX } from "@solidjs/web";
import { For, onSettled } from "solid-js";
import { GRID, moved, resized, type Box, type Edges } from "./grid";
import { multiview } from "./multiview";
import styles from "./multiview-screen.module.css";

/** Pixels that a cell keeps when it is made smaller. */
const LEAST = { width: 160, height: 112 };

const sides: Edges[] = [
  { y: "start" },
  { y: "end" },
  { x: "start" },
  { x: "end" },
  { x: "start", y: "start" },
  { x: "end", y: "start" },
  { x: "start", y: "end" },
  { x: "end", y: "end" },
];

const arrows: Partial<Record<string, [number, number]>> = {
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
  ArrowUp: [0, -1],
  ArrowDown: [0, 1],
};

/** A cell on the stage, which its bar moves and its edges resize. */
export function Frame(props: {
  id: string;
  title: string;
  /** Goes before the free part of the bar. */
  start?: JSX.Element;
  buttons: JSX.Element;
  children: JSX.Element;
}) {
  function stage(element: Element) {
    const { width, height } = element.closest("[data-stage]")!.getBoundingClientRect();
    return {
      width,
      height,
      least: {
        width: Math.ceil((LEAST.width / width) * GRID),
        height: Math.ceil((LEAST.height / height) * GRID),
      },
    };
  }

  let endDrag: (() => void) | undefined;
  onSettled(() => () => endDrag?.());

  /** Follows the pointer from a press until its release. Escape puts the cell back. */
  function drag(event: PointerEvent & { currentTarget: HTMLElement }, edges?: Edges) {
    const from = multiview.box(props.id);
    if (event.button !== 0 || !from) return;
    const { id } = props;
    const handle: HTMLElement = event.currentTarget;
    const { width, height, least } = stage(handle);
    const { clientX, clientY } = event;
    let wanted: Box | undefined;
    const over = new AbortController();
    const { signal } = over;
    const end = () => {
      over.abort();
      multiview.drag(undefined);
      endDrag = undefined;
    };
    endDrag = end;
    handle.setPointerCapture(event.pointerId);
    handle.addEventListener(
      "pointermove",
      (move) => {
        const dx = Math.round(((move.clientX - clientX) / width) * GRID);
        const dy = Math.round(((move.clientY - clientY) / height) * GRID);
        // A press that stays in place leaves the layout chosen.
        if (!wanted && !dx && !dy) return;
        wanted = edges ? resized(from, edges, dx, dy, least) : moved(from, dx, dy);
        multiview.drag({ id, box: wanted });
      },
      { signal },
    );
    handle.addEventListener(
      "pointerup",
      () => {
        end();
        if (wanted) multiview[edges ? "resize" : "drop"](id, wanted);
      },
      { signal },
    );
    handle.addEventListener("lostpointercapture", end, { signal });
    addEventListener("blur", end, { signal });
    // The stage has another size then, such as in fullscreen.
    addEventListener("resize", end, { signal });
    addEventListener(
      "keydown",
      (key) => {
        if (key.key !== "Escape") return;
        key.preventDefault();
        key.stopPropagation();
        end();
      },
      { signal, capture: true },
    );
  }

  function press(event: KeyboardEvent & { currentTarget: HTMLElement }) {
    const arrow = arrows[event.key];
    const from = multiview.box(props.id);
    if (!arrow || !from || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    if (event.shiftKey) {
      const { least } = stage(event.currentTarget);
      multiview.resize(props.id, resized(from, { x: "end", y: "end" }, ...arrow, least));
    } else multiview.nudge(props.id, ...arrow);
  }

  return (
    <div
      class={styles.cell}
      style={place(multiview.rect(props.id))}
      data-dragged={multiview.dragged()?.id === props.id ? "" : undefined}
    >
      <section class={styles.card} aria-label={props.title}>
        <header class={styles.bar}>
          {props.start}
          <button
            type="button"
            class={styles.handle}
            aria-label={`${props.title} 옮기기`}
            aria-description="화살표 키로 옮기고, Shift와 화살표 키로 크기를 바꿔요."
            onPointerDown={(event) => drag(event)}
            onKeyDown={press}
          />
          {props.buttons}
        </header>
        {props.children}
      </section>
      <For each={sides}>
        {(edges) => (
          <span
            class={styles.edge}
            data-x={edges.x}
            data-y={edges.y}
            onPointerDown={(event) => drag(event, edges)}
          />
        )}
      </For>
    </div>
  );
}

const percent = (fraction: number) => `${fraction * 100}%`;
/** Where a cell is, on the stage or in a small preview of it. */
export const place = (rect: Box | undefined): JSX.CSSProperties =>
  rect
    ? {
        left: percent(rect.x),
        top: percent(rect.y),
        width: percent(rect.width),
        height: percent(rect.height),
      }
    : { display: "none" };
