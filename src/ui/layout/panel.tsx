import type { JSX } from "@solidjs/web";
import styles from "./panel.module.css";

/** The opaque surface that holds a screen. Fills the height of its wrapper. */
export function Panel(props: {
  /** Leaves scrolling to the screen. */
  fixed?: boolean;
  children: JSX.Element;
}) {
  return (
    <main class={styles.panel} data-fixed={props.fixed ? "" : undefined}>
      {props.children}
    </main>
  );
}

/** Centers a screen's content in the panel. */
export function Page(props: { children: JSX.Element }) {
  return <div class={styles.page}>{props.children}</div>;
}
