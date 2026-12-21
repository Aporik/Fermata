import type { JSX } from "@solidjs/web";
import { Panel } from "../ui/layout/panel";
import styles from "./window.module.css";

/** The whole window, before the app itself is there. */
export function Window(props: { children: JSX.Element }) {
  return (
    <div class={styles.window}>
      <Panel>
        <div class={styles.content}>{props.children}</div>
      </Panel>
    </div>
  );
}
