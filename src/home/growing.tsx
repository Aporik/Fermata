import type { JSX } from "@solidjs/web";
import { createEffect, flush, onSettled } from "solid-js";
import { createKept } from "../ui/layout/kept-scroll";

/** Cards to add at a time. Each costs milliseconds to build. */
const STEP = 30;
/** How far below the view the end of the list may come before more is added. */
const AHEAD = "1200px";

/**
 * Shows a long list from its start and more of it as the person scrolls on. Going back shows as
 * much of it as before.
 */
export function Growing(props: { length: number; children: (count: () => number) => JSX.Element }) {
  let end!: HTMLDivElement;
  let more: IntersectionObserver | undefined;
  const [count, setCount] = createKept("count", STEP);
  onSettled(() => {
    more = new IntersectionObserver(
      (entries) => {
        if (!entries.at(-1)?.isIntersecting || count() >= props.length) return;
        setCount(count() + STEP);
        flush();
        look();
      },
      { root: end.closest("main"), rootMargin: AHEAD },
    );
    more.observe(end);
    return () => more?.disconnect();
  });
  /** An observer reports only changes, so this makes it report an end that is still near. */
  function look() {
    more?.unobserve(end);
    more?.observe(end);
  }
  createEffect(
    () => props.length,
    () => look(),
  );
  return (
    <>
      {props.children(count)}
      <div ref={(element) => (end = element)} />
    </>
  );
}
