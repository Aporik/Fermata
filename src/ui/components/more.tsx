import { Show } from "solid-js";
import { formatWhole } from "../format";
import { Button } from "./button";
import styles from "./more.module.css";

/** Shows more of a long list, while any of it is left out. */
export function More(props: { shown: number; total: number; onMore: () => void }) {
  return (
    <Show when={props.total > props.shown}>
      <div class={styles.more}>
        <Button size="sm" onClick={props.onMore}>
          더 보기 ({formatWhole(props.total - props.shown)})
        </Button>
      </div>
    </Show>
  );
}
