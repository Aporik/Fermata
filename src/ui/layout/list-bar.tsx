import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, createSignal, flush, onSettled, Show, untrack } from "solid-js";
import { Button, ButtonPlace, IconButton } from "../components/button";
import { openPopups, TYPED_IN } from "../components/popups";
import skeleton from "../components/skeleton.module.css";
import { passFocus } from "../focus-mark";
import { isPlainKey } from "./grid-keys";
import styles from "./list-bar.module.css";

/** What the bar covers of the view's top while it sticks, with the same space on both sides. */
export const BAR_COVERS = 58;

/**
 * The controls of a list. They stay at the top of the view while the list scrolls under them.
 */
export function ControlBar(props: {
  ref?: (element: HTMLDivElement) => void;
  children: JSX.Element;
  /** Sits at the other side. */
  end?: JSX.Element;
}) {
  return (
    <div class={styles.bar} ref={props.ref}>
      {props.children}
      <Show when={props.end}>{(end) => <div class={styles.end}>{end()}</div>}</Show>
    </div>
  );
}

/** Holds the place of a `ControlBar`, with a `ButtonPlace` per control. */
export function ControlBarSkeleton(props: {
  children: JSX.Element;
  /** The list has a selection mode. */
  selects?: boolean;
}) {
  return (
    <div class={[styles.bar, skeleton.place]}>
      {props.children}
      <Show when={props.selects}>
        <div class={styles.end}>
          <ButtonPlace icon="select" size="lg" />
        </div>
      </Show>
    </div>
  );
}

/** The keys of the chosen ones, or `undefined` outside selection mode. */
type Chosen = ReadonlySet<string> | undefined;

/**
 * A `ControlBar` with a button that starts selection mode. In the mode, Esc ends it and Ctrl+A
 * chooses everything.
 */
export function ListBar(props: {
  ref?: (element: HTMLDivElement) => void;
  chosen: Chosen;
  /** What the list shows, by key. */
  all: string[];
  onChoose: (chosen: Chosen) => void;
  /** What to do with the chosen ones. Each action calls `end` once it is done. */
  actions: (end: () => void) => JSX.Element;
  children?: JSX.Element;
}) {
  let end: HTMLDivElement | undefined;
  /** A focused card or button that goes away hands the focus to its successor. */
  function switchMode(next: Chosen) {
    const focused = document.activeElement;
    const row = focused?.closest("li");
    props.onChoose(next);
    flush();
    if (!focused || focused.isConnected) return;
    const card = row?.isConnected && row.querySelector<HTMLElement>("[data-card]");
    const successor = card || end?.querySelector("button");
    if (successor) passFocus(successor);
  }
  function press(event: KeyboardEvent) {
    const leaves = event.key === "Escape" && isPlainKey(event) && !event.repeat;
    const choosesAll =
      event.code === "KeyA" && event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
    if (!leaves && !choosesAll) return;
    if (event.defaultPrevented || event.isComposing || !end?.checkVisibility()) return;
    if (event.target instanceof Element && event.target.closest(TYPED_IN)) return;
    if (openPopups().length) return;
    event.preventDefault();
    if (leaves) switchMode(undefined);
    else props.onChoose(new Set(props.all));
  }
  createEffect(
    () => props.chosen !== undefined,
    (selecting) => {
      if (!selecting) return;
      // Before the UI SDK closes a popup with the same Esc, which would then look closed already.
      addEventListener("keydown", press, { capture: true });
      return () => removeEventListener("keydown", press, { capture: true });
    },
  );
  return (
    <ControlBar
      ref={props.ref}
      end={
        <div ref={(element) => (end = element)}>
          <Show
            when={props.chosen}
            fallback={
              <IconButton
                icon="select"
                label="선택"
                variant="float"
                size="lg"
                onClick={() => switchMode(new Set())}
              />
            }
          >
            {(chosen) => {
              const all = createMemo(() => props.all);
              const count = createMemo(() => all().filter((key) => chosen().has(key)).length);
              const everything = () => all().length > 0 && count() === all().length;
              return (
                <div class={styles.selection} role="toolbar" aria-label="선택한 항목">
                  <span class={styles.count}>
                    {count()}개<span class={styles.word}> 선택</span>
                  </span>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => props.onChoose(new Set(everything() ? [] : all()))}
                  >
                    {everything() ? "전체 해제" : "전체 선택"}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() =>
                      props.onChoose(new Set(all().filter((key) => !chosen().has(key))))
                    }
                  >
                    선택 반전
                  </Button>
                  <span class={styles.divider} />
                  {props.actions(() => switchMode(undefined))}
                  <IconButton
                    icon="close"
                    label="선택 끝내기"
                    variant="secondary"
                    size="sm"
                    onClick={() => switchMode(undefined)}
                  />
                </div>
              );
            }}
          </Show>
        </div>
      }
    >
      {props.children}
    </ControlBar>
  );
}

/**
 * Holds a `ControlBar` and its list. A change of the list that runs through `keepBar` leaves a bar that
 * sticks in place and starts the new list under it, even one shorter than the view.
 */
export function ListArea(props: {
  children: (bar: (element: HTMLDivElement) => void) => JSX.Element;
  ref: (keepBar: (change: () => void) => void) => void;
}) {
  let area: HTMLDivElement | undefined;
  let bar: HTMLDivElement | undefined;
  const [least, setLeast] = createSignal(0);

  const margin = () => (bar ? Number.parseFloat(getComputedStyle(bar).marginTop) : 0);
  /** How far the bar's resting place is above where it sticks. Not negative while it sticks. */
  function past(scroller: Element) {
    if (!area || !bar) return 0;
    const sticks =
      scroller.getBoundingClientRect().top + Number.parseFloat(getComputedStyle(bar).top);
    return sticks - area.getBoundingClientRect().top - margin();
  }

  untrack(() => props.ref)((change) => {
    const scroller = area?.closest("main");
    if (!scroller || past(scroller) < 0) return change();
    setLeast(scroller.clientHeight + margin());
    change();
    flush();
    scroller.scrollTop -= past(scroller);
  });

  onSettled(() => {
    const scroller = area?.closest("main");
    if (!scroller) return;
    const release = () => {
      if (least() && past(scroller) < 0) setLeast(0);
    };
    scroller.addEventListener("scroll", release, { passive: true });
    return () => scroller.removeEventListener("scroll", release);
  });

  return (
    <div
      class={styles.area}
      ref={(element) => (area = element)}
      style={{ "min-height": `${least()}px` }}
    >
      {props.children((element) => (bar = element))}
    </div>
  );
}
