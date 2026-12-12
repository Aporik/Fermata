import type { JSX } from "@solidjs/web";
import { Show, type ComponentProps } from "solid-js";
import { Icon } from "../components/icon";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-card.module.css";

/** One cell of a `VideoGrid`. Plain text without `href` and `selection`. */
export function VideoCard(
  props: ComponentProps<typeof Thumbnail> & {
    title: string;
    meta?: JSX.Element;
    href?: string;
    menu?: JSX.Element;
    /** Set while the grid selects. A click then selects the card instead of opening it. */
    selection?: { selected: boolean; onToggle: () => void };
  },
) {
  return (
    <li class={styles.card} data-selected={props.selection?.selected ? "" : undefined}>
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
              <Show when={props.href} fallback={props.title}>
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
      <Show when={!props.selection && props.menu}>
        {(menu) => <div class={styles.menu}>{menu()}</div>}
      </Show>
    </li>
  );
}
