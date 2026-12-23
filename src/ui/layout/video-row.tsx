import type { JSX } from "@solidjs/web";
import { Match, Repeat, Show, Switch } from "solid-js";
import { IconButton } from "../components/button";
import { Icon } from "../components/icon";
import { ContextMenu, Menu } from "../components/menu";
import { Bar } from "../components/skeleton";
import skeleton from "../components/skeleton.module.css";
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
  /** Where the row lies in a list that keeps only some of its rows in the page. */
  virtual?: { top: number; place: number; count: number };
  /**
   * Set while the list selects. A click then selects the row instead of opening it, or does nothing
   * without `onToggle`.
   */
  selection?: { selected: boolean; onToggle?: () => void };
}) {
  return (
    <ContextMenu
      disabled={!props.menu || props.selection !== undefined}
      menu={props.menu?.()}
      render={(trigger, content) => (
        <li
          {...trigger}
          class={styles.row}
          data-size={props.size}
          data-interactive={
            (props.selection ? props.selection.onToggle : props.href || props.onOpen)
              ? ""
              : undefined
          }
          data-selected={props.selection?.selected ? "" : undefined}
          data-current={props.current ? "" : undefined}
          aria-current={props.current ? "true" : undefined}
          aria-posinset={props.virtual && props.virtual.place + 1}
          aria-setsize={props.virtual?.count}
          style={{ top: props.virtual && `${props.virtual.top}px` }}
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
            <Show when={props.selection?.onToggle}>
              <span class={styles.mark}>
                <Show when={props.selection?.selected}>
                  <Icon name="check" />
                </Show>
              </span>
            </Show>
          </div>
          <div class={[styles.text, { [styles.dim]: props.dim }]}>
            <h2 class={styles.title}>
              <Switch fallback={props.title}>
                <Match when={props.selection}>
                  {(selection) => (
                    <Show when={selection().onToggle} fallback={props.title}>
                      {(toggle) => (
                        <button
                          type="button"
                          role="checkbox"
                          aria-checked={selection().selected ? "true" : "false"}
                          data-card=""
                          onClick={() => toggle()()}
                        >
                          {props.title}
                        </button>
                      )}
                    </Show>
                  )}
                </Match>
                <Match when={props.href}>
                  {(href) => (
                    <a
                      data-card=""
                      href={href()}
                      draggable="false"
                      onClick={(event) => {
                        if (followsHere(event)) props.onFollow?.();
                      }}
                    >
                      {props.title}
                    </a>
                  )}
                </Match>
                <Match when={props.onOpen}>
                  {(open) => (
                    <button type="button" onClick={() => open()()}>
                      {props.title}
                    </button>
                  )}
                </Match>
              </Switch>
            </h2>
            <div class={styles.meta}>{props.meta}</div>
          </div>
          <Show when={props.selection ? undefined : props.menu}>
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
  /** The rows have nothing before their thumbnail. */
  plain?: boolean;
}) {
  return (
    <div class={[styles.skeletons, skeleton.place]} role="status" aria-label={props.label}>
      <Repeat count={Math.min(props.count ?? 6, MOST_PLACES)}>
        {() => (
          <div class={styles.row} aria-hidden="true">
            <Show when={!props.plain}>
              <span class={styles.lead} />
            </Show>
            <div class={styles.thumbnail}>
              <Thumbnail shape="row" place />
            </div>
            <div class={styles.text}>
              <div class={styles.title}>
                <Bar width="60%" />
              </div>
              <div class={styles.meta}>
                <Bar width="30%" />
              </div>
            </div>
          </div>
        )}
      </Repeat>
    </div>
  );
}
