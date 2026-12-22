import type { JSX } from "@solidjs/web";
import { flush, onSettled } from "solid-js";
import { motion } from "../motion";
import { Icon } from "./icon";
import styles from "./sortable-list.module.css";

/** A press that moves less than this is a click. */
const SLACK = 5;
/** How near the pointer comes to the end of the view before the view scrolls. */
const EDGE = 48;
/** How far a row can be dragged past the first and the last one. */
const PAST = 12;

type Move = (from: number, to: number) => void;

/**
 * An `ol` whose `li` rows move by dragging any part of them but their menu, or with the arrow keys
 * on a `DragHandle`. A finger drags only by the handle, since it scrolls by the rest of the row.
 */
export function SortableList(props: {
  class: string;
  ref?: (element: HTMLOListElement) => void;
  /** Leave it out while the rows cannot move. */
  onMove?: Move;
  children: JSX.Element;
}) {
  let list!: HTMLOListElement;
  onSettled(() => sortByDragging(list, () => props.onMove));
  return (
    <ol
      ref={(element) => {
        list = element;
        props.ref?.(element);
      }}
      class={[styles.list, props.class]}
      onKeyDown={(event) => {
        const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
        const handle = handleAt(event.target);
        const move = props.onMove;
        if (!step || !handle || !move) return;
        event.preventDefault();
        const from = [...list.children].findIndex((row) => row.contains(handle));
        const to = from + step;
        if (to < 0 || to >= list.children.length) return;
        move(from, to);
        flush();
        // A row that moves in the page loses the focus.
        handle.focus();
      }}
    >
      {props.children}
    </ol>
  );
}

export function DragHandle(props: { label: string }) {
  return (
    <button
      type="button"
      class={styles.handle}
      data-drag-handle
      aria-label={`${props.label} 옮기기`}
    >
      <Icon name="drag" />
    </button>
  );
}

const handleAt = (target: EventTarget | null) =>
  target instanceof Element ? target.closest<HTMLElement>("[data-drag-handle]") : null;

/** What scrolls the list. */
function scrollerOf(list: HTMLElement) {
  for (let parent = list.parentElement; parent; parent = parent.parentElement)
    if (/auto|scroll/.test(getComputedStyle(parent).overflowY)) return parent;
  return document.documentElement;
}

interface Press {
  row: HTMLElement;
  pointer: number;
  y: number;
}

interface Drag {
  row: HTMLElement;
  rows: HTMLElement[];
  scroller: HTMLElement;
  /** The middle of each row as the drag began. */
  middles: number[];
  /** How far the others move to make room. */
  room: number;
  from: number;
  to: number;
  startY: number;
  startScroll: number;
  y: number;
  frame: number;
}

/** Marks a row that still comes to rest, which the next drag stops. */
const SETTLE = "settle";

/** Springs each row from where the drag left it to where the list now puts it. */
function settle(rows: HTMLElement[], left: number[], dropped: HTMLElement) {
  const timing = motion("--spring-move");
  if (!timing) return;
  for (const [index, row] of rows.entries()) {
    const by = (left[index] ?? 0) - row.getBoundingClientRect().top;
    if (Math.abs(by) < 1) continue;
    // The dropped row stays over the others until it lands.
    const over = row === dropped ? { zIndex: [1, 1] } : {};
    row.animate({ translate: [`0 ${by}px`, "0 0"], ...over }, { ...timing, id: SETTLE });
  }
}

/** The dragged row follows the pointer while the others make room. Escape puts it back. */
function sortByDragging(list: HTMLElement, onMove: () => Move | undefined) {
  let press: Press | undefined;
  let drag: Drag | undefined;
  let eatClick = false;

  function lift({ row, pointer, y }: Press): Drag {
    const rows = [...list.children].filter((child) => child instanceof HTMLElement);
    // A row that still slides would be measured on its way, and would not follow the pointer.
    for (const other of rows)
      for (const animation of other.getAnimations())
        if (animation.id === SETTLE) animation.cancel();
    const boxes = rows.map((other) => other.getBoundingClientRect());
    const from = rows.indexOf(row);
    const gap = boxes[1] && boxes[0] ? boxes[1].top - boxes[0].bottom : 0;
    const scroller = scrollerOf(list);
    list.dataset.sorting = "";
    row.dataset.lifted = "";
    row.setPointerCapture(pointer);
    return {
      row,
      rows,
      scroller,
      middles: boxes.map((box) => box.top + box.height / 2),
      room: boxes[from].height + gap,
      from,
      to: from,
      startY: y,
      startScroll: scroller.scrollTop,
      y,
      frame: requestAnimationFrame(scroll),
    };
  }

  function place(current: Drag) {
    const { rows, middles, from, room } = current;
    const start = middles[from];
    const moved = current.y - current.startY + current.scroller.scrollTop - current.startScroll;
    const middle = Math.min(
      Math.max(start + moved, middles[0] - PAST),
      middles[middles.length - 1] + PAST,
    );
    current.row.style.translate = `0 ${middle - start}px`;
    let to = from;
    while (to > 0 && middle < middles[to - 1]) to--;
    while (to < rows.length - 1 && middle > middles[to + 1]) to++;
    if (to === current.to) return;
    current.to = to;
    rows.forEach((row, index) => {
      if (index === from) return;
      const up = index > from && index <= to;
      const down = index < from && index >= to;
      row.style.translate = up ? `0 ${-room}px` : down ? `0 ${room}px` : "";
    });
  }

  function scroll() {
    if (!drag) return;
    const view = drag.scroller.getBoundingClientRect();
    const over =
      Math.min(0, drag.y - (view.top + EDGE)) + Math.max(0, drag.y - (view.bottom - EDGE));
    if (over !== 0) {
      drag.scroller.scrollTop += Math.max(-EDGE, Math.min(EDGE, over)) / 3;
      place(drag);
    }
    drag.frame = requestAnimationFrame(scroll);
  }

  function stop(keep: boolean) {
    const ended = drag;
    press = undefined;
    drag = undefined;
    removeEventListener("pointermove", follow);
    removeEventListener("pointerup", release);
    removeEventListener("pointercancel", cancel);
    removeEventListener("keydown", escape, { capture: true });
    if (!ended) return;
    cancelAnimationFrame(ended.frame);
    const left = ended.rows.map((row) => row.getBoundingClientRect().top);
    delete list.dataset.sorting;
    delete ended.row.dataset.lifted;
    for (const row of ended.rows) row.style.translate = "";
    eatClick = true;
    // A release outside the list ends in no click here.
    setTimeout(() => (eatClick = false));
    // The list may have changed under the drag, which leaves the places it counted wrong.
    const same =
      list.children.length === ended.rows.length &&
      ended.rows.every((row, index) => list.children[index] === row);
    if (keep && same && ended.to !== ended.from) {
      onMove()?.(ended.from, ended.to);
      // The row takes its new place in the frame that drops it.
      flush();
    }
    if (same) settle(ended.rows, left, ended.row);
  }

  function follow(event: PointerEvent) {
    if (event.pointerId !== press?.pointer) return;
    if (!drag && Math.abs(event.clientY - press.y) < SLACK) return;
    drag ??= lift(press);
    drag.y = event.clientY;
    place(drag);
  }

  const release = (event: PointerEvent) => event.pointerId === press?.pointer && stop(true);
  const cancel = () => stop(false);
  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !drag) return;
    event.preventDefault();
    event.stopPropagation();
    stop(false);
  }

  function down(event: PointerEvent) {
    stop(false);
    eatClick = false;
    const { target } = event;
    if (event.button !== 0 || !onMove() || !(target instanceof Element)) return;
    const handle = handleAt(target);
    if (event.pointerType === "touch" && !handle) return;
    // The row's menu, which opens inside the row, and its button keep their own presses.
    if (target.closest("[aria-haspopup], [role='menu']")) return;
    const row = target.closest("li");
    if (row?.parentElement !== list) return;
    press = { row, pointer: event.pointerId, y: event.clientY };
    addEventListener("pointermove", follow);
    addEventListener("pointerup", release);
    addEventListener("pointercancel", cancel);
    addEventListener("keydown", escape, { capture: true });
  }

  /** The release that ends a drag is no click on the row below it. */
  function click(event: MouseEvent) {
    if (!eatClick) return;
    eatClick = false;
    event.preventDefault();
    event.stopPropagation();
  }

  list.addEventListener("pointerdown", down);
  list.addEventListener("click", click, { capture: true });
  return () => {
    stop(false);
    list.removeEventListener("pointerdown", down);
    list.removeEventListener("click", click, { capture: true });
  };
}
