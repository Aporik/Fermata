import type { JSX } from "@solidjs/web";
import styles from "./alert.module.css";
import { Icon, type IconName } from "./icon";

const icons = { warning: "warning", danger: "error", info: "info" } satisfies Record<
  string,
  IconName
>;

export function Alert(props: {
  tone: keyof typeof icons;
  title: string;
  /** Takes the place of the icon of the tone. */
  icon?: IconName;
  children?: JSX.Element;
  action?: JSX.Element;
}) {
  return (
    <div
      class={styles.alert}
      data-tone={props.tone}
      role={props.tone === "info" ? "status" : "alert"}
    >
      <Icon name={props.icon ?? icons[props.tone]} size={18} />
      <div class={styles.text}>
        <p class={styles.title}>{props.title}</p>
        <p class={styles.description}>{props.children}</p>
      </div>
      {props.action}
    </div>
  );
}
