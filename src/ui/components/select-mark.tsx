import { Show } from "solid-js";
import { Icon } from "./icon";
import styles from "./select-mark.module.css";

/** Stands in the corner of a card while its list selects. */
export function SelectMark(props: {
  selected: boolean;
  /** Stands on the page or a card in its color, not on a picture. */
  plain?: boolean;
}) {
  return (
    <span
      class={styles.mark}
      data-selected={props.selected ? "" : undefined}
      data-plain={props.plain ? "" : undefined}
      aria-hidden="true"
    >
      <Show when={props.selected}>
        <Icon name="check" />
      </Show>
    </span>
  );
}
