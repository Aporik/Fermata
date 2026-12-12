import type { JSX } from "@solidjs/web";
import styles from "./empty.module.css";
import { Icon, type IconName } from "./icon";

export function Empty(props: {
  icon: IconName;
  title: string;
  children: JSX.Element;
  action?: JSX.Element;
}) {
  return (
    <div class={styles.empty}>
      <span class={styles.tile}>
        <Icon name={props.icon} size={26} />
      </span>
      <h2 class={styles.title}>{props.title}</h2>
      <p class={styles.description}>{props.children}</p>
      {props.action}
    </div>
  );
}
