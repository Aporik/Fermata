import type { JSX } from "@solidjs/web";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-row.module.css";

/** One `li` of a playlist, or of a queue next to the player with `compact`. */
export function VideoRow(props: {
  size: "row" | "compact";
  /** The place in the list, with the drag handle when rows can move. */
  lead: JSX.Element;
  title: string;
  meta: JSX.Element;
  image?: string;
  href: string;
  menu: JSX.Element;
  current?: boolean;
  dim?: boolean;
}) {
  return (
    <li
      class={styles.row}
      data-size={props.size}
      data-current={props.current ? "" : undefined}
      aria-current={props.current ? "true" : undefined}
    >
      <span class={styles.lead}>{props.lead}</span>
      <div class={[styles.thumbnail, { [styles.dim]: props.dim }]}>
        <Thumbnail shape={props.size} image={props.image} />
      </div>
      <div class={[styles.text, { [styles.dim]: props.dim }]}>
        <h2 class={styles.title}>
          <a href={props.href} draggable="false">
            {props.title}
          </a>
        </h2>
        <div class={styles.meta}>{props.meta}</div>
      </div>
      <div class={styles.menu}>{props.menu}</div>
    </li>
  );
}
