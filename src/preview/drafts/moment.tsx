import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { Icon } from "../../ui/components/icon";
import { formatClock } from "../../ui/format";
import styles from "./moment.module.css";

export function Moments(props: { children: JSX.Element }) {
  return <ol class={styles.moments}>{props.children}</ol>;
}

/** A line that moves the player to its time. */
export function Moment(props: {
  lead?: JSX.Element;
  at: number;
  current?: boolean;
  /** For a line that only separates the others. */
  dim?: boolean;
  onSeek: (seconds: number) => void;
  children: JSX.Element;
}) {
  return (
    <li>
      <button
        type="button"
        class={styles.moment}
        data-dim={props.dim ? "" : undefined}
        aria-current={props.current ? "true" : undefined}
        onClick={() => props.onSeek(props.at)}
      >
        <span class={styles.lead}>
          <Show when={props.current} fallback={props.lead}>
            <Icon name="play" size={12} />
          </Show>
        </span>
        {props.children}
        <span class={styles.at}>{formatClock(props.at)}</span>
      </button>
    </li>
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
