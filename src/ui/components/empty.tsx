import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import styles from "./empty.module.css";
import { Icon, type IconName } from "./icon";

export function Empty(props: {
  icon: IconName;
  title: string;
  /** How to fill it, where the title and the action do not say it. */
  children?: JSX.Element;
  action?: JSX.Element;
}) {
  return (
    <div class={styles.empty}>
      <span class={styles.tile}>
        <Icon name={props.icon} size={26} />
      </span>
      <h2 class={styles.title}>{props.title}</h2>
      <Show when={props.children}>{(text) => <p class={styles.description}>{text()}</p>}</Show>
      <Show when={props.action}>{(action) => <div class={styles.action}>{action()}</div>}</Show>
    </div>
  );
}
