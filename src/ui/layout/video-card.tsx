import type { JSX } from "@solidjs/web";
import { Match, Switch, Show, type ComponentProps } from "solid-js";
import { IconButton } from "../components/button";
import { NameInput, type Rename } from "../components/name-input";
import { ContextMenu, Menu } from "../components/menu";
import { SelectMark } from "../components/select-mark";
import { Bar } from "../components/skeleton";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-card.module.css";
import { followsHere } from "./link";

/** One cell of a `VideoGrid`. */
export function VideoCard(
  props: ComponentProps<typeof Thumbnail> & {
    title: string;
    /** Set while the person changes the title in its place. */
    rename?: Rename;
    /** One element per fact. */
    meta?: JSX.Element;
    /** A line under the facts, such as the state of a save or a recording. */
    detail?: JSX.Element;
    href?: string;
    /** Runs as the link is followed, before the route changes. */
    onFollow?: () => void;
    /** Opens something over the page, in place of `href`. */
    onOpen?: () => void;
    /** Opens from a button and on a right click. A short card has no room for the button. */
    menu?: () => JSX.Element;
    dim?: boolean;
    /** Shows layers behind the thumbnail, for a card of a list of videos. */
    stack?: boolean;
    /** Names the menu button. */
    menuLabel?: string;
    /** Set while the grid selects. A click then selects the card instead of opening it. */
    selection?: { selected: boolean; onToggle?: () => void };
  },
) {
  return (
    <ContextMenu
      disabled={!props.menu || props.selection !== undefined}
      menu={props.menu?.()}
      render={(trigger, content) => (
        <li
          {...trigger}
          class={styles.card}
          data-selected={props.selection?.selected ? "" : undefined}
          data-dim={props.dim ? "" : undefined}
          data-stack={props.stack ? "" : undefined}
        >
          <div class={styles.thumbnail}>
            <Thumbnail
              image={props.image}
              icon={props.icon}
              shape={props.shape}
              upright={props.upright}
              status={props.status}
              badge={props.badge}
              watched={props.watched}
            />
            <Show when={props.selection}>
              {(selection) => <SelectMark selected={selection().selected} />}
            </Show>
          </div>
          <div class={styles.text}>
            <h2 class={styles.title}>
              <Switch
                fallback={
                  <span data-card="" class={styles.target} tabindex={-1}>
                    {props.title}
                  </span>
                }
              >
                <Match when={props.rename}>
                  {(rename) => (
                    <NameInput label={rename().label} value={props.title} onEnd={rename().onEnd} />
                  )}
                </Match>
                <Match when={props.selection}>
                  {(selection) => (
                    <button
                      type="button"
                      role="checkbox"
                      aria-checked={selection().selected ? "true" : "false"}
                      data-card=""
                      class={styles.target}
                      onClick={() => selection().onToggle?.()}
                    >
                      <span class={styles.name}>{props.title}</span>
                    </button>
                  )}
                </Match>
                <Match when={props.onOpen}>
                  <button
                    type="button"
                    data-card=""
                    class={styles.target}
                    onClick={() => props.onOpen?.()}
                  >
                    <span class={styles.name}>{props.title}</span>
                  </button>
                </Match>
                <Match when={props.href}>
                  {(href) => (
                    <a
                      data-card=""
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
                </Match>
              </Switch>
            </h2>
            <Show when={props.meta}>{(meta) => <div class={styles.meta}>{meta()}</div>}</Show>
            <Show when={props.detail}>
              {(detail) => <div class={styles.detail}>{detail()}</div>}
            </Show>
          </div>
          <Show when={props.menu && !props.selection && props.shape !== "short"}>
            <div class={styles.menu}>
              <Menu
                align="end"
                trigger={(button) => (
                  <IconButton
                    {...button}
                    icon="moreVertical"
                    label={props.menuLabel ?? "영상 메뉴"}
                    shape="tall"
                  />
                )}
              >
                {props.menu?.()}
              </Menu>
            </div>
          </Show>
          {content}
        </li>
      )}
    />
  );
}

/** Holds the place of a `VideoCard` while a first load runs. */
export function VideoCardPlace(props: Pick<ComponentProps<typeof VideoCard>, "shape" | "stack">) {
  return (
    <li class={styles.card} data-stack={props.stack ? "" : undefined}>
      <div class={styles.thumbnail}>
        <Thumbnail shape={props.shape} place />
      </div>
      <div class={styles.text}>
        <div class={styles.title}>
          <Bar width="85%" />
        </div>
        <Show when={props.shape !== "short"}>
          <div class={styles.meta}>
            <Bar width="45%" />
          </div>
        </Show>
      </div>
    </li>
  );
}
