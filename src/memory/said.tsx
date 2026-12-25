import { Show } from "solid-js";
import type { Said } from "./rows";
import styles from "./said.module.css";

/** What was said, in Korean where it is saved, over the original when `original`. */
export function SaidText(props: { said: Said; original: boolean }) {
  return (
    <span class={styles.said}>
      <span>{props.said.textKo ?? props.said.text}</span>
      <Show when={props.original && props.said.textKo !== null}>
        <span class={styles.original} lang="ja">
          {props.said.text}
        </span>
      </Show>
    </span>
  );
}
