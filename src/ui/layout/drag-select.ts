const HOLD = 400;
/** A press that moves farther than this is no hold. */
const SLACK = 8;
/** How near the pointer comes to the end of the view before the view scrolls. */
const EDGE = 56;

/** `keys` from one to the other, in either order. None once either left the list. */
export function keysBetween(keys: string[], from: string, to: string) {
  const [first, last] = [keys.indexOf(from), keys.indexOf(to)].sort((a, b) => a - b);
  return first < 0 ? [] : keys.slice(first, last + 1);
}

/** What `dragSelect` needs to know of the grid. */
export interface Selecting {
  /** `undefined` outside selection mode. */
  chosen: () => ReadonlySet<string> | undefined;
  onChange: (chosen: ReadonlySet<string>) => void;
  /** Whether holding a card starts selection mode. It does by default. */
  holds?: () => boolean;
  keyOf: (card: Element) => string | undefined;
  /** What a drag from one card to the other covers. See `keysBetween`. */
  between: (from: string, to: string) => string[];
}

interface Drag {
  anchor: string;
  /** What the drag does to the cards it covers, the opposite of what the first one was. */
  choose: boolean;
  before: ReadonlySet<string>;
  /** What the drag last chose. Any other selection was made elsewhere, which ends the drag. */
  wrote: ReadonlySet<string>;
  last: string;
  moved: boolean;
  x: number;
  y: number;
}

/**
 * Selects by mouse as OshiArchive does. Holding a card starts selection mode with it. In the mode,
 * dragging from a card covers every card up to the pointer, and scrolls at the ends of the view.
 */
export function dragSelect(list: HTMLElement, scroller: HTMLElement, selecting: Selecting) {
  let hold: { card: HTMLElement; timer: number; x: number; y: number } | undefined;
  let drag: Drag | undefined;
  let frame: number | undefined;
  let eatClick = false;

  const cardAt = (target: Element | null | undefined) => {
    const card = target?.closest<HTMLElement>("li");
    return card?.parentElement === list && card.querySelector("[data-card]") ? card : undefined;
  };
  const start = (
    anchor: string,
    choose: boolean,
    before: ReadonlySet<string>,
    wrote: ReadonlySet<string>,
    at: PointerEvent,
  ) =>
    (drag = {
      anchor,
      choose,
      before,
      wrote,
      last: anchor,
      moved: false,
      x: at.clientX,
      y: at.clientY,
    });

  function release() {
    if (!hold) return;
    clearTimeout(hold.timer);
    delete hold.card.dataset.held;
    hold = undefined;
  }

  function cover(current: Drag, to: string) {
    const chosen = new Set(current.before);
    for (const key of selecting.between(current.anchor, to)) {
      if (current.choose) chosen.add(key);
      else chosen.delete(key);
    }
    current.last = to;
    current.wrote = chosen;
    selecting.onChange(chosen);
  }

  function reach(current: Drag) {
    const card = cardAt(document.elementFromPoint(current.x, current.y));
    const key = card && selecting.keyOf(card);
    if (key === undefined || key === current.last) return false;
    cover(current, key);
    return true;
  }

  function scroll() {
    if (!drag) return;
    if (selecting.chosen() !== drag.wrote) return stop();
    const view = scroller.getBoundingClientRect();
    const over =
      Math.min(0, drag.y - (view.top + EDGE)) + Math.max(0, drag.y - (view.bottom - EDGE));
    if (over !== 0) {
      scroller.scrollTop += Math.max(-EDGE, Math.min(EDGE, over)) / 3;
      reach(drag);
    }
    frame = requestAnimationFrame(scroll);
  }

  function stop() {
    release();
    if (frame !== undefined) cancelAnimationFrame(frame);
    frame = undefined;
    drag = undefined;
  }

  function press(event: PointerEvent) {
    stop();
    eatClick = false;
    if (event.button !== 0 || !(event.target instanceof Element)) return;
    // An open menu is inside its card.
    if (event.target.closest("[role='menu']")) return;
    // A link or button over the card keeps its own press. The date passes its press on.
    const control = event.target.closest("a, button");
    const card = !control || control.matches("[data-card]") ? cardAt(event.target) : undefined;
    if (!card) return;
    const key = selecting.keyOf(card);
    if (key === undefined) return;
    const chosen = selecting.chosen();
    if (chosen) {
      // A card that the pointer can carry out of the app keeps its drag.
      if (card.querySelector<HTMLElement>("[data-card]")?.draggable) return;
      start(key, !chosen.has(key), chosen, chosen, event);
      return;
    }
    if (selecting.holds?.() === false) return;
    card.dataset.held = "";
    const timer = window.setTimeout(() => {
      release();
      eatClick = true;
      const first = new Set([key]);
      selecting.onChange(first);
      start(key, true, new Set(), first, event);
    }, HOLD);
    hold = { card, timer, x: event.clientX, y: event.clientY };
  }

  function move(event: PointerEvent) {
    if (hold && Math.hypot(event.clientX - hold.x, event.clientY - hold.y) > SLACK) release();
    if (!drag) return;
    // Released where the list did not hear of it, or a key changed the selection.
    if (event.buttons === 0 || selecting.chosen() !== drag.wrote) return stop();
    drag.x = event.clientX;
    drag.y = event.clientY;
    if (!reach(drag) || drag.moved) return;
    drag.moved = true;
    list.setPointerCapture(event.pointerId);
    frame = requestAnimationFrame(scroll);
  }

  /**
   * A drag that covers cards goes on over a card that could be carried out of the app. Otherwise the
   * card goes, which is no hold, and the release after it is no click.
   */
  function carry(event: DragEvent) {
    if (drag) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    stop();
    eatClick = true;
  }

  function lift() {
    if (drag?.moved) eatClick = true;
    stop();
    // A card that changed since the press gets no click.
    setTimeout(() => (eatClick = false));
  }

  /** The release that ends a hold or a drag is no click on the card below it. */
  function click(event: MouseEvent) {
    // A key's click is no release. Windows takes the release of a card carried out of the app.
    if (!eatClick || event.detail === 0) return;
    eatClick = false;
    event.preventDefault();
    event.stopPropagation();
  }

  list.addEventListener("pointerdown", press);
  list.addEventListener("pointermove", move);
  list.addEventListener("pointerup", lift);
  list.addEventListener("pointercancel", stop);
  list.addEventListener("dragstart", carry, { capture: true });
  list.addEventListener("pointerleave", release);
  list.addEventListener("click", click, { capture: true });
  return () => {
    stop();
    list.removeEventListener("pointerdown", press);
    list.removeEventListener("pointermove", move);
    list.removeEventListener("pointerup", lift);
    list.removeEventListener("pointercancel", stop);
    list.removeEventListener("dragstart", carry, { capture: true });
    list.removeEventListener("pointerleave", release);
    list.removeEventListener("click", click, { capture: true });
  };
}
