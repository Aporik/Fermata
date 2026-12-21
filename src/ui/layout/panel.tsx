import type { JSX } from "@solidjs/web";
import { onSettled, untrack } from "solid-js";
import { keepScroll } from "./kept-scroll";
import styles from "./panel.module.css";

/**
 * The opaque surface that holds a screen. Fills the height of its wrapper. Going back returns it to
 * where it was scrolled to.
 */
export function Panel(props: {
  /** Leaves scrolling to the screen. */
  fixed?: boolean;
  children: JSX.Element;
}) {
  let main: HTMLElement | undefined;
  onSettled(() => (main && !untrack(() => props.fixed) ? keepScroll(main) : undefined));
  return (
    <main
      ref={(element) => (main = element)}
      class={styles.panel}
      data-fixed={props.fixed ? "" : undefined}
    >
      {props.children}
    </main>
  );
}

/** Centers a screen's content in the panel. */
export function Page(props: { children: JSX.Element }) {
  return <div class={styles.page}>{props.children}</div>;
}
