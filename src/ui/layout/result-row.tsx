import type { JSX } from "@solidjs/web";
import { Repeat, Show, type ComponentProps } from "solid-js";
import { IconButton } from "../components/button";
import { ContextMenu, Menu } from "../components/menu";
import { Bar } from "../components/skeleton";
import skeleton from "../components/skeleton.module.css";
import { Thumbnail } from "../components/thumbnail";
import styles from "./result-row.module.css";
import { followsHere } from "./link";

/** One `li` of search results. The children say where the video comes from and why it matches. */
export function ResultRow(
  props: Omit<ComponentProps<typeof Thumbnail>, "shape"> & {
    title: JSX.Element;
    href?: string;
    /** Runs as the link is followed, before the route changes. */
    onFollow?: () => void;
    /** Opens from a button and on a right click. */
    menu?: () => JSX.Element;
    dim?: boolean;
    children: JSX.Element;
  },
) {
  return (
    <ContextMenu
      disabled={!props.menu}
      menu={props.menu?.()}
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
              <Show when={props.href} fallback={props.title}>
                {(href) => (
                  <a
                    class={styles.target}
                    href={href()}
                    draggable="false"
                    onClick={(event) => {
                      if (followsHere(event)) props.onFollow?.();
                    }}
                  >
                    {props.title}
                  </a>
                )}
              </Show>
            </h2>
            {props.children}
          </div>
          <Show when={props.menu}>
            {(menu) => (
              <div class={styles.menu}>
                <Menu
                  align="end"
                  trigger={(button) => (
                    <IconButton {...button} icon="moreVertical" label="영상 메뉴" shape="tall" />
                  )}
                >
                  {menu()()}
                </Menu>
              </div>
            )}
          </Show>
          {content}
        </li>
      )}
    />
  );
}

/** Holds the places of result rows while a first load runs. */
export function ResultRowsSkeleton(props: {
  label: string;
  /** What stands under the title of each row. */
  children: () => JSX.Element;
}) {
  return (
    <div class={[styles.skeletons, skeleton.place]} role="status" aria-label={props.label}>
      <Repeat count={5}>
        {() => (
          <div class={styles.row} aria-hidden="true">
            <div class={styles.thumbnail}>
              <Thumbnail place />
            </div>
            <div class={styles.text}>
              <div class={styles.title}>
                <Bar width="70%" />
              </div>
              {props.children()}
            </div>
          </div>
        )}
      </Repeat>
    </div>
  );
}
