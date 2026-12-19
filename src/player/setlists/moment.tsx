import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";
import type { Song } from "../../desktop/bindings";
import { ContextMenu } from "../../ui/components/menu";
import styles from "./moment.module.css";

export function Moments(props: { children: JSX.Element }) {
  return <ol class={styles.moments}>{props.children}</ol>;
}

/** A line of a setlist that moves the player to its time, when it has one there. */
export function Moment(props: {
  /** Seconds on the item's clock. */
  at: number | undefined;
  dim?: boolean;
  onSeek: (seconds: number) => void;
  /** Opens on a right click. */
  menu?: () => JSX.Element;
  children: JSX.Element;
}) {
  return (
    <ContextMenu
      disabled={!props.menu}
      menu={props.menu?.()}
      render={(trigger, content) => (
        <li {...trigger}>
          <button
            type="button"
            class={styles.moment}
            data-dim={props.dim ? "" : undefined}
            disabled={props.at === undefined}
            onClick={() => {
              if (props.at !== undefined) props.onSeek(props.at);
            }}
          >
            {props.children}
          </button>
          {content}
        </li>
      )}
    />
  );
}

/** The songs of a line, each title with its artist below. */
export function Songs(props: { songs: Song[] }) {
  return (
    <span class={styles.songs}>
      <For each={props.songs} keyed={false}>
        {(song) => (
          <span class={styles.text}>
            <span class={styles.title}>{song().title}</span>
            <Show when={song().artist}>
              <span class={styles.artist}>{song().artist}</span>
            </Show>
          </span>
        )}
      </For>
    </span>
  );
}
