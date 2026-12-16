import type { JSX } from "@solidjs/web";
import { Show, type ComponentProps } from "solid-js";
import { IconButton } from "../components/button";
import { Icon } from "../components/icon";
import { ContextMenu, Menu } from "../components/menu";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-card.module.css";

/** One cell of a `VideoGrid`. */
export function VideoCard(
  props: ComponentProps<typeof Thumbnail> & {
    title: string;
    /** One element per fact. */
    meta?: JSX.Element;
    href?: string;
    onOpen?: () => void;
    /** Opens from a button and on a right click. A short card has no room for the button. */
    menu?: () => JSX.Element;
    dim?: boolean;
    /** Set while the grid selects. A click then selects the card instead of opening it. */
    selection?: { selected: boolean; onToggle: () => void };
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
        >
          <div class={styles.thumbnail}>
            <Thumbnail
              image={props.image}
              shape={props.shape}
              status={props.status}
              badge={props.badge}
              watched={props.watched}
            />
            <Show when={props.selection}>
              {(selection) => (
                <span class={styles.mark}>
                  <Show when={selection().selected}>
                    <Icon name="check" />
                  </Show>
                </span>
              )}
            </Show>
          </div>
          <div class={styles.text}>
            <h2 class={styles.title}>
              <Show
                when={props.selection}
                fallback={
                  <Show
                    when={props.href}
                    fallback={
                      <Show when={props.onOpen} fallback={props.title}>
                        <button
                          type="button"
                          class={styles.target}
                          onClick={() => props.onOpen?.()}
                        >
                          {props.title}
                        </button>
                      </Show>
                    }
                  >
                    {(href) => (
                      <a class={styles.target} href={href()} draggable="false">
                        {props.title}
                      </a>
                    )}
                  </Show>
                }
              >
                {(selection) => (
                  <button
                    type="button"
                    role="checkbox"
                    aria-checked={selection().selected ? "true" : "false"}
                    class={styles.target}
                    onClick={() => selection().onToggle()}
                  >
                    {props.title}
                  </button>
                )}
              </Show>
            </h2>
            <Show when={props.meta}>{(meta) => <div class={styles.meta}>{meta()}</div>}</Show>
          </div>
          <Show when={props.menu && !props.selection && props.shape !== "short"}>
            <div class={styles.menu}>
              <Menu
                align="end"
                trigger={(button) => (
                  <IconButton {...button} icon="moreVertical" label="영상 메뉴" shape="tall" />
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
