import type { JSX } from "@solidjs/web";
import { IconButton } from "../components/button";
import { ContextMenu, Menu } from "../components/menu";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-row.module.css";

/** One `li` of a playlist, or of a queue next to the player with `compact`. */
export function VideoRow(props: {
  size: "row" | "compact";
  /** The place in the list, with a `DragHandle` when rows can move. */
  lead: JSX.Element;
  title: string;
  /** One element per fact. */
  meta: JSX.Element;
  image?: string;
  badge?: JSX.Element;
  href: string;
  /** Opens from a button and on a right click. */
  menu: () => JSX.Element;
  current?: boolean;
  dim?: boolean;
}) {
  return (
    <ContextMenu
      menu={props.menu()}
      render={(trigger, content) => (
        <li
          {...trigger}
          class={styles.row}
          data-size={props.size}
          data-current={props.current ? "" : undefined}
          aria-current={props.current ? "true" : undefined}
        >
          <span class={styles.lead}>{props.lead}</span>
          <div class={[styles.thumbnail, { [styles.dim]: props.dim }]}>
            <Thumbnail shape={props.size} image={props.image} badge={props.badge} />
          </div>
          <div class={[styles.text, { [styles.dim]: props.dim }]}>
            <h2 class={styles.title}>
              <a href={props.href} draggable="false">
                {props.title}
              </a>
            </h2>
            <div class={styles.meta}>{props.meta}</div>
          </div>
          <div class={styles.menu}>
            <Menu
              align="end"
              trigger={(button) => (
                <IconButton {...button} icon="moreVertical" label="영상 메뉴" size="sm" />
              )}
            >
              {props.menu()}
            </Menu>
          </div>
          {content}
        </li>
      )}
    />
  );
}
