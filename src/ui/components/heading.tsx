import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import styles from "./heading.module.css";

export function PageTitle(props: { children: JSX.Element; action?: JSX.Element }) {
  return (
    <header class={styles.page}>
      <h1>{props.children}</h1>
      {props.action}
    </header>
  );
}

export function SectionHead(props: {
  children: JSX.Element;
  count?: number;
  action?: JSX.Element;
}) {
  return (
    <header class={styles.section}>
      <h2>{props.children}</h2>
      <Show when={props.count !== undefined}>
        <span class={styles.count}>{props.count}</span>
      </Show>
      {props.action}
    </header>
  );
}
