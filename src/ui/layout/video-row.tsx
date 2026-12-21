import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";
import { IconButton } from "../components/button";
import { ContextMenu, Menu } from "../components/menu";
import type { Status } from "../components/status";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-row.module.css";
import { followsHere } from "./link";

/** One `li` of a playlist, or of a queue next to the player with `compact`. */
export function VideoRow(props: {
  size: "row" | "compact";
  /** The place in the list, with a `DragHandle` when rows can move. */
  lead?: JSX.Element;
  title: string;
  /** One element per fact. */
  meta: JSX.Element;
  image?: string;
  status?: Status;
  badge?: JSX.Element;
  /** Watched part, from 0 to 1. */
  watched?: number;
  href?: string;
  /** Runs as the link is followed, before the route changes. */
  onFollow?: () => void;
  /** Opens the row in place, where it has no `href`. */
  onOpen?: () => void;
  /** Opens from a button and on a right click. */
  menu?: () => JSX.Element;
  /** Names the menu button. */
  menuLabel?: string;
  current?: boolean;
  dim?: boolean;
}) {
  return (
    <ContextMenu
      disabled={!props.menu}
      menu={props.menu?.()}
      render={(trigger, content) => (
        <li
          {...trigger}
          class={styles.row}
          data-size={props.size}
          data-interactive={props.href || props.onOpen ? "" : undefined}
          data-current={props.current ? "" : undefined}
          aria-current={props.current ? "true" : undefined}
        >
          <Show when={props.lead}>{(lead) => <span class={styles.lead}>{lead()}</span>}</Show>
          <div class={[styles.thumbnail, { [styles.dim]: props.dim }]}>
            <Thumbnail
              shape={props.size}
              image={props.image}
              status={props.status}
              badge={props.badge}
              watched={props.watched}
            />
          </div>
          <div class={[styles.text, { [styles.dim]: props.dim }]}>
            <h2 class={styles.title}>
              <Show
                when={props.href}
                fallback={
                  <Show when={props.onOpen} fallback={props.title}>
                    {(open) => (
                      <button type="button" onClick={() => open()()}>
                        {props.title}
                      </button>
                    )}
                  </Show>
                }
              >
                {(href) => (
                  <a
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
            <div class={styles.meta}>{props.meta}</div>
          </div>
          <Show when={props.menu}>
            {(menu) => (
              <div class={styles.menu}>
                <Menu
                  align="end"
                  trigger={(button) => (
                    <IconButton
                      {...button}
                      icon="moreVertical"
                      label={props.menuLabel ?? "영상 메뉴"}
                      size="sm"
                    />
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

/** As many places as a few screens show, however long the list is. */
const MOST_PLACES = 50;

/** Holds the places of `row` rows while a first load runs. */
export function VideoRowsSkeleton(props: {
  label: string;
  /** How many rows come, where that is known. */
  count?: number;
}) {
  return (
    <div class={styles.skeletons} role="status" aria-label={props.label}>
      <For each={Array.from({ length: Math.min(props.count ?? 6, MOST_PLACES) })}>
        {() => (
          <div class={[styles.row, styles.skeleton]}>
            <span class={styles.lead} />
            <div class={styles.thumbnail}>
              <Thumbnail shape="row" />
            </div>
            <div class={styles.text}>
              <span />
              <span />
            </div>
          </div>
        )}
      </For>
    </div>
  );
}
