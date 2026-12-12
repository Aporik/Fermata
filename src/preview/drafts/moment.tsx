import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { ContextMenu } from "../../ui/components/menu";
import styles from "./moment.module.css";

export function Moments(props: { children: JSX.Element }) {
  return <ol class={styles.moments}>{props.children}</ol>;
}

/** A line of a setlist that moves the player to its time. */
export function Moment(props: {
  /** The number of a song. */
  number?: number;
  at: number;
  current?: boolean;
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
        <li {...trigger}>
          <button
            type="button"
            class={styles.moment}
            data-dim={props.number === undefined ? "" : undefined}
            aria-current={props.current ? "true" : undefined}
            onClick={() => props.onSeek(props.at)}
          >
            <span class={styles.lead}>
              <Show when={props.current} fallback={props.number}>
                <span class={styles.bars} data-playing={props.playing ? "" : undefined}>
                  <i />
                  <i />
                  <i />
                </span>
              </Show>
            </span>
            {props.children}
          </button>
          {content}
        </li>
      )}
    />
  );
}

export function SongText(props: { title: string; artist?: string }) {
  return (
    <span class={styles.text}>
      <span class={styles.title}>{props.title}</span>
      <Show when={props.artist}>
        <span class={styles.artist}>{props.artist}</span>
      </Show>
    </span>
  );
}
