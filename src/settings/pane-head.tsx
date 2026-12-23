import { Show } from "solid-js";
import { IconButton } from "../ui/components/button";
import styles from "./pane-head.module.css";

/** Names what the window shows and stays at its top, so nothing scrolls under the close button. */
export function PaneHead(props: {
  /** Lets the page take this as its name. */
  id?: string;
  title: string;
  /** Leaves a page that stands in place of its category. */
  onBack?: () => void;
}) {
  return (
    <header class={styles.head}>
      <Show when={props.onBack}>
        {(back) => (
          <IconButton icon="chevronLeft" label="뒤로" size="sm" onClick={() => back()()} />
        )}
      </Show>
      <h3 id={props.id}>{props.title}</h3>
    </header>
  );
}
