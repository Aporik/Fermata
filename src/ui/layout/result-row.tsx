import type { JSX } from "@solidjs/web";
import { For, Match, Show, Switch, type ComponentProps } from "solid-js";
import { IconButton } from "../components/button";
import { ContextMenu, Menu } from "../components/menu";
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
    onOpen?: () => void;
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
              <Switch fallback={props.title}>
                <Match when={props.href}>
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
                </Match>
                <Match when={props.onOpen}>
                  <button type="button" class={styles.target} onClick={() => props.onOpen?.()}>
                    {props.title}
                  </button>
                </Match>
              </Switch>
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
export function ResultRowsSkeleton(props: { label: string }) {
  return (
    <div class={styles.skeletons} role="status" aria-label={props.label}>
      <For each={Array.from({ length: 5 })}>
        {() => (
          <div class={styles.skeleton}>
            <span />
            <span />
          </div>
        )}
      </For>
    </div>
  );
}
