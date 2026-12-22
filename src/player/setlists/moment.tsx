import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";
import type { Song } from "../../desktop/bindings";
import { ContextMenu } from "../../ui/components/menu";
import styles from "./moment.module.css";

/** A line of a setlist that moves the player to its time, when it has one there. */
export function Moment(props: {
  /** Seconds on the player's bar. */
  at: number | undefined;
  dim?: boolean;
  /** The line plays now. */
  current?: boolean;
  /** Names the line for the list that keeps it in view. */
  entry?: string;
  /** Moves the bars of the current line. */
  playing?: boolean;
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
        <li {...trigger} data-entry={props.entry}>
          <button
            type="button"
            class={styles.moment}
            data-highlight=""
            data-dim={props.dim ? "" : undefined}
            aria-current={props.current ? "true" : undefined}
            disabled={props.at === undefined}
            onClick={() => {
              if (props.at !== undefined) props.onSeek(props.at);
            }}
          >
            {props.children}
            <Show when={props.current}>
              <span class={styles.bars} data-playing={props.playing ? "" : undefined}>
                <i />
                <i />
                <i />
              </span>
            </Show>
          </button>
          {content}
        </li>
      )}
    />
  );
}

/** The songs of a line, each title with its artist below. */
export function Songs(props: { songs: Pick<Song, "title" | "artist">[] }) {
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
