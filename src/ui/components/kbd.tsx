import type { JSX } from "@solidjs/web";
import styles from "./kbd.module.css";

export function Kbd(props: { children: JSX.Element }) {
  return <kbd class={styles.kbd}>{props.children}</kbd>;
}
