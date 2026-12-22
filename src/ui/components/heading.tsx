import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { formatWhole } from "../format";
import styles from "./heading.module.css";
import { Icon } from "./icon";

export function PageTitle(props: {
  children: JSX.Element;
  /** The page this one belongs to. */
  parent?: { label: string; href: string };
  count?: number;
  action?: JSX.Element;
}) {
  return (
    <header class={styles.page}>
      <Show when={props.parent}>
        {(parent) => (
          <a class={styles.parent} href={parent().href}>
            {parent().label}
            <Icon name="chevronRight" size={18} />
          </a>
        )}
      </Show>
      <h1>{props.children}</h1>
      <Show when={props.count !== undefined}>
        <span class={styles.count}>{formatWhole(props.count ?? 0)}개</span>
      </Show>
      {/* The box keeps the end while a popup opens beside its button. */}
      <div class={styles.action}>{props.action}</div>
    </header>
  );
}

export function SectionHead(props: {
  children: JSX.Element;
  count?: number;
  /** What the section holds. */
  note?: string;
  action?: JSX.Element;
}) {
  return (
    <header class={styles.section}>
      <h2>{props.children}</h2>
      <Show when={props.note}>
        <span class={styles.note}>{props.note}</span>
      </Show>
      <Show when={props.count !== undefined}>
        <span class={styles.count}>{formatWhole(props.count ?? 0)}</span>
      </Show>
      {/* The box keeps the end while a popup opens beside its button. */}
      <div class={styles.action}>{props.action}</div>
    </header>
  );
}
