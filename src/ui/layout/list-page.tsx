import type { JSX } from "@solidjs/web";
import { Thumbnail } from "../components/thumbnail";
import styles from "./list-page.module.css";

/** A list of videos with its summary beside it, which moves above it in a narrow window. */
export function ListPage(props: {
  /** The cover, from the first video. */
  image?: string;
  /** What kind of list it is, linking to every list of that kind. */
  kind: { label: string; href: string };
  name: string;
  count: string;
  actions: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <div class={styles.page}>
      <aside class={styles.hero}>
        <Thumbnail shape="hero" image={props.image} />
        <a class={styles.kind} href={props.kind.href}>
          {props.kind.label}
        </a>
        <h1 class={styles.name}>{props.name}</h1>
        <p class={styles.count}>{props.count}</p>
        <div class={styles.actions}>{props.actions}</div>
      </aside>
      <div class={styles.list}>{props.children}</div>
    </div>
  );
}
