import { createEffect } from "solid-js";

/**
 * Tells when the end of a list comes within `ahead` of the view, such as `600px` below it.
 *
 * An observer reports only changes, so an end that stays near is told again only after `grown`
 * changes. `onNear` can also run twice for the same rows.
 */
export function ListEnd(props: { ahead: string; grown: unknown; onNear: () => void }) {
  let end: HTMLDivElement | undefined;
  createEffect(
    () => props.grown,
    () => {
      if (!end) return;
      const observer = new IntersectionObserver(
        (entries) => {
          // Several moves can arrive at once, the latest last.
          if (entries.at(-1)?.isIntersecting) props.onNear();
        },
        { root: end.closest("main"), rootMargin: props.ahead },
      );
      observer.observe(end);
      return () => observer.disconnect();
    },
  );
  return <div ref={(element) => (end = element)} />;
}
