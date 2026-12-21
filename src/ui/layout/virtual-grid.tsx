import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, createSignal, flush, For, onSettled, untrack } from "solid-js";
import { dragSelect } from "./drag-select";
import { topOf, windowOf, type Rows, type Window } from "./rows";
import { VideoGrid } from "./video-grid";
import styles from "./video-grid.module.css";

/** Rows to keep ready on each side of the view. */
const SPARE = 3;
/** Rendered first, to learn the layout from. */
const FIRST = 6;
/** Milliseconds without scrolling before the place is reported. */
const REST = 150;

/** Where a list was scrolled to: the first card in view and how far it was below the view's top. */
export interface Place {
  key: string;
  offset: number;
}

/**
 * A `VideoGrid` of any length. A card costs milliseconds to build, so only the rows near the view
 * of the `main` around it exist. Cards have to be `VideoCard`s. The arrow keys, Home and End move
 * between them, also from a card that scrolled away with the focus.
 */
export function VirtualGrid<T>(props: {
  shape?: "card" | "short";
  items: T[];
  key: (item: T) => string;
  /** Where to start, for a list that the person returns to. */
  place?: Place;
  /** How much of the view's top a bar covers. */
  covered: number;
  /** Runs once scrolling has rested. */
  onPlace?: (place: Place) => void;
  /** The cards chosen by key, or `undefined` outside selection mode. */
  chosen: ReadonlySet<string> | undefined;
  onChoose: (chosen: ReadonlySet<string>) => void;
  children: (item: () => T, index: () => number) => JSX.Element;
}) {
  let list: HTMLUListElement | undefined;
  let scroller: HTMLElement | undefined;
  let columns = 1;
  let gap = 0;
  let width = 0;
  let heights = new Map<number, number>();
  /** Stands in for the height of a row that never rendered. */
  let usual = 0;
  /** The card that left the window with the focus, which the list holds meanwhile. */
  let left: string | undefined;
  const [shown, setShown] = createSignal<Window & { columns: number }>(
    { from: 0, to: FIRST, before: 0, after: 0, columns: 1 },
    {
      equals: (a, b) =>
        a.from === b.from &&
        a.to === b.to &&
        a.before === b.before &&
        a.after === b.after &&
        a.columns === b.columns,
    },
  );
  const first = createMemo(() => shown().from * shown().columns);
  const items = createMemo(() => props.items.slice(first(), shown().to * shown().columns));

  /** The rendered cards, which lie between the two spaces. */
  const cards = () => [...(list?.children ?? [])].slice(1, -1);
  /** What the rendered cards start with. */
  const start = () => untrack(() => first());
  const all = () => untrack(() => props.items);
  const indexOf = (card: Element) => start() + cards().indexOf(card);

  function keyOf(card: Element) {
    const item = all()[indexOf(card)];
    return item === undefined ? undefined : props.key(item);
  }
  const placeOf = (key: string | undefined) => all().findIndex((item) => props.key(item) === key);

  function rows(): Rows {
    return {
      count: Math.ceil(all().length / columns),
      gap,
      height: (row) => heights.get(row) ?? usual,
    };
  }

  /** Learns the layout from the rendered cards. */
  function measure() {
    if (!list) return;
    const style = getComputedStyle(list);
    const next = columnsOf(style);
    if (next !== columns || list.clientWidth !== width) heights = new Map();
    columns = next;
    width = list.clientWidth;
    gap = Number.parseFloat(style.rowGap) || 0;
    const rendered = cards();
    if (!rendered.length) return;
    // The last layout may have started its rows elsewhere.
    if (start() % columns === 0)
      for (let i = 0; i < rendered.length; i += columns)
        heights.set((start() + i) / columns, rendered[i].getBoundingClientRect().height);
    const known = [...heights.values()];
    usual = known.length
      ? known.reduce((sum, height) => sum + height, 0) / known.length
      : rendered[0].getBoundingClientRect().height;
  }

  /** Where the grid starts in the view. */
  const top = () =>
    list && scroller ? list.getBoundingClientRect().top - scroller.getBoundingClientRect().top : 0;

  function update() {
    // A hidden screen has no layout.
    if (!list || !scroller || list.clientWidth === 0) return;
    // Another number of columns moves every card, so the first one in view has to be found again.
    const moved = width > 0 && columnsOf(getComputedStyle(list)) !== columns;
    const kept = moved ? place() : undefined;
    measure();
    const next = { ...windowOf(rows(), top(), scroller.clientHeight, SPARE), columns };
    const focused = cards().find((card) => card.contains(document.activeElement));
    if (focused) {
      const row = Math.floor(indexOf(focused) / columns);
      if (row < next.from || row >= next.to) {
        left = keyOf(focused);
        list.focus({ preventScroll: true });
      }
    }
    setShown(next);
    if (kept) goToSoon(kept);
  }

  /** Scrolls until `row` starts `offset` below the top of the view, and renders what is there. */
  function scrollTo(row: number, offset: number) {
    // The first pass goes by estimates, and the next ones by the rows it rendered.
    for (let pass = 0; pass < 3; pass++) {
      const miss = top() + topOf(rows(), row) - offset;
      if (pass > 0 && Math.abs(miss) < 1) return;
      if (scroller) scroller.scrollTop += miss;
      update();
      flush();
      measure();
    }
  }

  function place(): Place | undefined {
    const at = cards().find(
      (card) =>
        scroller && card.getBoundingClientRect().bottom > scroller.getBoundingClientRect().top,
    );
    const key = at && keyOf(at);
    if (!at || key === undefined || !scroller) return undefined;
    const offset = at.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
    return { key, offset };
  }

  /**
   * Scrolls to where `place` was, if its card is still in the list. Waits for the callback around
   * it, which may not render at once, and still comes before the next paint.
   */
  function goToSoon({ key, offset }: Place) {
    queueMicrotask(() => {
      const index = placeOf(key);
      if (index < 0 || !list?.isConnected) return;
      flush();
      measure();
      scrollTo(Math.floor(index / columns), offset);
    });
  }

  function step(from: number, key: string) {
    const last = all().length - 1;
    const row = Math.floor(from / columns);
    switch (key) {
      case "ArrowRight":
        return from + 1;
      case "ArrowLeft":
        return from - 1;
      case "ArrowDown":
        return row < Math.floor(last / columns) ? Math.min(from + columns, last) : undefined;
      case "ArrowUp":
        return from - columns;
      case "Home":
        return 0;
      case "End":
        return last;
      default:
        return undefined;
    }
  }

  /** The place of the card that `target` is the link or button of, or -1. */
  function indexAt(target: Element) {
    const card = cards().find((card) => card.contains(target));
    return card && target.matches("[data-card]") ? indexOf(card) : -1;
  }

  function press(event: KeyboardEvent) {
    const { target } = event;
    if (!(target instanceof Element)) return;
    const from = target === list ? placeOf(left) : indexAt(target);
    if (from < 0) return;
    if (target !== list) left = undefined;
    // Alt with an arrow goes back or forward.
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const next = step(from, event.key);
    if (next === undefined || next < 0 || next >= all().length || !scroller) return;
    event.preventDefault();
    const row = Math.floor(next / columns);
    const above = top() + topOf(rows(), row);
    const lowest = scroller.clientHeight - rows().height(row) - gap;
    if (above < props.covered) scrollTo(row, props.covered);
    else if (above > lowest) scrollTo(row, Math.max(props.covered, lowest));
    cards()
      [next - start()]?.querySelector<HTMLElement>("[data-card]")
      ?.focus({ preventScroll: true });
  }

  onSettled(() => {
    if (list) list.tabIndex = -1;
    scroller = list?.closest("main") ?? undefined;
    if (!list || !scroller) return;
    const view = scroller;
    update();
    const kept = untrack(() => props.place);
    if (kept) goToSoon(kept);
    const sizes = new ResizeObserver(update);
    sizes.observe(list);
    sizes.observe(view);
    let resting: number | undefined;
    const report = () => {
      const now = place();
      if (now) props.onPlace?.(now);
    };
    const scrolled = () => {
      update();
      clearTimeout(resting);
      resting = window.setTimeout(report, REST);
    };
    view.addEventListener("scroll", scrolled, { passive: true });
    list.addEventListener("keydown", press);
    const release = dragSelect(list, view, {
      chosen: () => props.chosen,
      onChange: (chosen) => props.onChoose(chosen),
      keyOf,
      between: (from, to) => {
        const [first, last] = [placeOf(from), placeOf(to)].sort((a, b) => a - b);
        return first < 0
          ? []
          : all()
              .slice(first, last + 1)
              .map((item) => props.key(item));
      },
    });
    return () => {
      sizes.disconnect();
      clearTimeout(resting);
      view.removeEventListener("scroll", scrolled);
      release();
    };
  });
  createEffect(
    () => props.items,
    () => update(),
  );

  return (
    <VideoGrid shape={props.shape} ref={(element) => (list = element)}>
      <Space height={shown().before} />
      <For each={items()} keyed={(item) => props.key(item)}>
        {(item, index) => props.children(item, () => first() + index())}
      </For>
      <Space height={shown().after} />
    </VideoGrid>
  );
}

const columnsOf = (list: CSSStyleDeclaration) => list.gridTemplateColumns.split(" ").length;

/** Stands in for rows that are not rendered, so the page keeps its length. */
function Space(props: { height: number }) {
  return (
    <li
      class={styles.space}
      hidden={props.height === 0}
      aria-hidden="true"
      style={{ height: `${props.height}px` }}
    />
  );
}
