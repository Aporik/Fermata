import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, flush, For, onSettled, untrack } from "solid-js";
import { isGliding, shiftScroll } from "../smooth-wheel";
import { dragSelect, keysBetween } from "./drag-select";
import { isPlainKey, type ListControls } from "./grid-keys";
import { placedStep, touching, type Box, type Placement } from "./placed";
import styles from "./placed-list.module.css";

/** How far around the view items are kept ready, and how far it moves before they change. */
const SPARE = 600;
const STEP = 200;
/** Room below an item that the list scrolled to. */
const BELOW = 12;

const nowhere: Placement = { boxes: [], headings: [], height: 0, flow: "rows" };

const styleOf = (box: Box): JSX.CSSProperties => ({
  left: `${box.x}px`,
  top: `${box.y}px`,
  width: `${box.width}px`,
  height: `${box.height}px`,
});

/**
 * A list of any length whose items lie where `place` puts them. Only those near the view of the
 * `main` around it exist. Every size is known before anything renders, so nothing moves as pictures
 * load and going back finds the same place. The arrow keys, Home and End move between the items.
 */
export function PlacedList<T>(props: {
  label: string;
  items: T[];
  key: (item: T) => string;
  /** Lays `items` out at a width. Runs again when what it reads changes. */
  place: (width: number) => Placement;
  heading?: (group: () => string) => JSX.Element;
  /** How much of the view's top a bar covers. */
  covered: number;
  /** The items chosen by key, or `undefined` outside selection mode. */
  chosen: ReadonlySet<string> | undefined;
  onChoose: (chosen: ReadonlySet<string>) => void;
  ref?: (controls: ListControls) => void;
  /** Renders one `li` with a `[data-card]` in it, at `style`. */
  children: (item: () => T, style: () => JSX.CSSProperties) => JSX.Element;
}) {
  let list!: HTMLUListElement;
  let scroller: HTMLElement | undefined;
  const [width, setWidth] = createSignal(0);
  const placement = createMemo(() => (width() > 0 ? props.place(width()) : nowhere));
  /** The stretch of the list to render. */
  const [view, setView] = createSignal(
    { top: 0, bottom: 0 },
    { equals: (a, b) => a.top === b.top && a.bottom === b.bottom },
  );
  /** The item with the focus, which stays rendered wherever the list scrolls to. */
  const [held, setHeld] = createSignal<string>();
  const shown = createMemo(() => {
    const { boxes } = placement();
    const { top, bottom } = view();
    const indexes = touching(boxes, top, bottom);
    const focused = held();
    const at =
      focused === undefined ? -1 : props.items.findIndex((it) => props.key(it) === focused);
    if (at >= 0 && at < boxes.length && !indexes.includes(at)) indexes.push(at);
    return indexes
      .sort((a, b) => a - b)
      .map((index) => ({
        key: props.key(props.items[index]),
        item: props.items[index],
        box: boxes[index],
      }));
  });
  const headings = createMemo(() => {
    const { top, bottom } = view();
    return placement().headings.filter(({ y, height }) => y + height > top && y < bottom);
  });

  const now = () => untrack(() => ({ items: props.items, placement: placement() }));
  const indexOf = (key: string | undefined) =>
    now().items.findIndex((item) => untrack(() => props.key(item)) === key);
  const cardAt = (target: Element) => {
    const card = target.closest("li");
    return card?.parentElement === list ? card : undefined;
  };
  const keyOf = (card: Element) => untrack(() => shown())[[...list.children].indexOf(card)]?.key;

  /** How far the view's top is below the list's. */
  const past = () =>
    scroller ? scroller.getBoundingClientRect().top - list.getBoundingClientRect().top : 0;

  function look() {
    if (!scroller) return;
    const top = past();
    setView({
      top: Math.floor((top - SPARE) / STEP) * STEP,
      bottom: Math.ceil((top + scroller.clientHeight + SPARE) / STEP) * STEP,
    });
  }

  /** Lays the list out at its new width, with the first item in view where it was. */
  function resize() {
    // A hidden screen has no layout.
    if (!scroller || list.clientWidth === 0) return;
    if (list.clientWidth !== untrack(() => width())) {
      const top = past() + untrack(() => props.covered);
      const { boxes } = now().placement;
      const first = top > 0 ? boxes.findIndex((box) => box.y + box.height > top) : -1;
      const before = boxes[first]?.y;
      setWidth(list.clientWidth);
      flush();
      const after = now().placement.boxes[first]?.y;
      if (before !== undefined && after !== undefined && after !== before) {
        if (isGliding(scroller)) shiftScroll(scroller, after - before);
        else scroller.scrollTop += after - before;
      }
    }
    look();
  }

  function reveal(key: string) {
    const index = indexOf(key);
    const box = now().placement.boxes[index];
    if (!box || !scroller) return;
    const top = box.y - past();
    const highest = untrack(() => props.covered);
    const lowest = Math.max(highest, scroller.clientHeight - box.height - BELOW);
    if (top < highest) scroller.scrollTop += top - highest;
    else if (top > lowest) scroller.scrollTop += top - lowest;
    look();
    flush();
  }

  function cardOf(key: string) {
    const place = untrack(() => shown()).findIndex((entry) => entry.key === key);
    return list.children[place]?.querySelector<HTMLElement>("[data-card]") ?? undefined;
  }

  function press(event: KeyboardEvent) {
    const { target } = event;
    if (!(target instanceof Element) || !target.matches("[data-card]") || !isPlainKey(event))
      return;
    const card = cardAt(target);
    const from = card ? indexOf(keyOf(card)) : -1;
    if (from < 0) return;
    const next = placedStep(now().placement, from, event.key);
    if (next === undefined) return;
    event.preventDefault();
    const key = untrack(() => props.key(props.items[next]));
    reveal(key);
    cardOf(key)?.focus({ preventScroll: true });
  }

  untrack(() => props.ref)?.({ reveal, cardOf });

  onSettled(() => {
    scroller = list.closest("main") ?? undefined;
    if (!scroller) return;
    const view = scroller;
    setWidth(list.clientWidth);
    look();
    const sizes = new ResizeObserver(resize);
    sizes.observe(list);
    sizes.observe(view);
    view.addEventListener("scroll", look, { passive: true });
    const release = dragSelect(list, view, {
      chosen: () => props.chosen,
      onChange: (chosen) => props.onChoose(chosen),
      keyOf,
      between: (from, to) =>
        keysBetween(
          now().items.map((item) => props.key(item)),
          from,
          to,
        ),
    });
    return () => {
      sizes.disconnect();
      view.removeEventListener("scroll", look);
      release();
    };
  });

  return (
    <div class={styles.area} style={{ height: `${placement().height}px` }}>
      <For each={headings()} keyed={(heading) => heading.group}>
        {(heading) => (
          <div class={styles.heading} style={styleOf(heading())}>
            {props.heading?.(() => heading().group)}
          </div>
        )}
      </For>
      <ul
        ref={(element) => (list = element)}
        class={styles.list}
        aria-label={props.label}
        onKeyDown={press}
        onFocusIn={(event) => {
          const card = event.target instanceof Element ? cardAt(event.target) : undefined;
          setHeld(card && keyOf(card));
        }}
        onFocusOut={() => setHeld(undefined)}
      >
        <For each={shown()} keyed={(entry) => entry.key}>
          {(entry) =>
            props.children(
              () => entry().item,
              () => styleOf(entry().box),
            )
          }
        </For>
      </ul>
    </div>
  );
}
