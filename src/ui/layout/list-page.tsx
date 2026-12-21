import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { NameInput, type Rename } from "../components/name-input";
import { Thumbnail } from "../components/thumbnail";
import styles from "./list-page.module.css";
import { VideoRowsSkeleton } from "./video-row";

/** A list of videos with its summary beside it, which moves above it in a narrow window. */
export function ListPage(props: {
  /** The cover, from the first video. */
  image?: string;
  /** What kind of list it is, linking to every list of that kind. */
  kind: { label: string; href: string };
  name: string;
  /** Set while the person changes the name in its place. */
  rename?: Rename;
  count: string;
  /** Optional facts below the count, such as publisher or last observation. */
  meta?: JSX.Element;
  actions?: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <div class={styles.page}>
      <aside class={styles.hero}>
        <Thumbnail shape="hero" image={props.image} />
        <a class={styles.kind} href={props.kind.href}>
          {props.kind.label}
        </a>
        <h1 class={styles.name}>
          <Show when={props.rename} fallback={props.name}>
            {(rename) => (
              <NameInput label={rename().label} value={props.name} onEnd={rename().onEnd} />
            )}
          </Show>
        </h1>
        <p class={styles.count}>{props.count}</p>
        <Show when={props.meta}>{(meta) => <div class={styles.meta}>{meta()}</div>}</Show>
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
export function ListPageSkeleton(props: { label: string; bar?: boolean }) {
  return (
    <div class={styles.page}>
      <div class={[styles.hero, styles.skeleton]} aria-hidden="true">
        <Thumbnail shape="hero" />
        <span />
        <span />
        <span />
      </div>
      <div class={styles.list} data-bar={props.bar ? "" : undefined}>
        <VideoRowsSkeleton label={props.label} />
      </div>
    </div>
  );
}
