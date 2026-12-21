import type { JSX } from "@solidjs/web";
import { Panel } from "../ui/layout/panel";
import { useTitleBar, WindowButtons } from "../ui/layout/window-frame";
import styles from "./window.module.css";

/** The whole window, before the app itself is there. */
export function Window(props: { children?: JSX.Element }) {
  return (
    <div class={styles.window}>
      <header class={styles.bar} onMouseDown={useTitleBar()}>
        <WindowButtons />
      </header>
      <Panel>
        <div class={styles.content}>{props.children}</div>
      </Panel>
    </div>
  );
}
