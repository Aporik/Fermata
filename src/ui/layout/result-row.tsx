import type { JSX } from "@solidjs/web";
import type { ComponentProps } from "solid-js";
import { IconButton } from "../components/button";
import { ContextMenu, Menu } from "../components/menu";
import { Thumbnail } from "../components/thumbnail";
import styles from "./result-row.module.css";

/** One `li` of search results. The children say where the video comes from and why it matches. */
export function ResultRow(
  props: Omit<ComponentProps<typeof Thumbnail>, "shape"> & {
    title: JSX.Element;
    href: string;
    /** Opens from a button and on a right click. */
    menu: () => JSX.Element;
    dim?: boolean;
    children: JSX.Element;
  },
) {
  return (
    <ContextMenu
      menu={props.menu()}
      render={(trigger, content) => (
        <li {...trigger} class={styles.row} data-dim={props.dim ? "" : undefined}>
          <div class={styles.thumbnail}>
            <Thumbnail
              image={props.image}
              status={props.status}
              badge={props.badge}
              watched={props.watched}
            />
          </div>
          <div class={styles.text}>
            <h2 class={styles.title}>
              <a href={props.href} draggable="false">
                {props.title}
              </a>
            </h2>
            {props.children}
          </div>
          <div class={styles.menu}>
            <Menu
              align="end"
              trigger={(button) => (
                <IconButton {...button} icon="moreVertical" label="영상 메뉴" shape="tall" />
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
