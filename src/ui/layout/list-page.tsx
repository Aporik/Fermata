import type { JSX } from "@solidjs/web";
import { Show, type ComponentProps } from "solid-js";
import { NameInput, type Rename } from "../components/name-input";
import { Bar } from "../components/skeleton";
import skeleton from "../components/skeleton.module.css";
import { Thumbnail } from "../components/thumbnail";
import styles from "./list-page.module.css";
import { VideoRowsSkeleton } from "./video-row";

/** A list of videos with its summary beside it. */
export function ListPage(props: {
  /** The cover, from the first video. */
  image?: string;
  name: string;
  /** Set while the person changes the name in its place. */
  rename?: Rename;
  count: string;
  /** Optional facts below the count, such as the publisher. */
  meta?: JSX.Element;
  actions?: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <div class={styles.page}>
      <aside class={styles.hero}>
        <Thumbnail shape="hero" image={props.image} />
        <div class={styles.text}>
          <h1 class={styles.name}>
            <Show when={props.rename} fallback={props.name}>
              {(rename) => (
                <NameInput label={rename().label} value={props.name} onEnd={rename().onEnd} />
              )}
            </Show>
          </h1>
          <p class={styles.count}>{props.count}</p>
          <Show when={props.meta}>{(meta) => <div class={styles.meta}>{meta()}</div>}</Show>
        </div>
        <Show when={props.actions}>
          {(actions) => <div class={styles.actions}>{actions()}</div>}
        </Show>
        <Show when={props.image}>
          {(image) => <img class={styles.backdrop} src={image()} alt="" draggable="false" />}
        </Show>
      </aside>
      <div class={styles.list}>{props.children}</div>
    </div>
  );
}

/** Holds the places of a `ListPage` and its rows while a first load runs. */
export function ListPageSkeleton(
  props: Pick<ComponentProps<typeof ListPage>, "meta" | "actions"> & {
    label: string;
    bar?: boolean;
  },
) {
  return (
    <div class={styles.page}>
      <aside class={styles.hero}>
        <div class={skeleton.place}>
          <Thumbnail shape="hero" place />
        </div>
        <div class={[styles.text, skeleton.place]}>
          <div class={styles.name}>
            <Bar width="70%" />
          </div>
          <div class={styles.count}>
            <Bar width="88px" />
          </div>
          <Show when={props.meta}>{(meta) => <div class={styles.meta}>{meta()}</div>}</Show>
        </div>
        <div class={styles.actions}>{props.actions}</div>
      </aside>
      <div class={styles.list} data-bar={props.bar ? "" : undefined}>
        <VideoRowsSkeleton label={props.label} />
      </div>
    </div>
  );
}
