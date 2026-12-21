import { For, Show } from "solid-js";
import { TimedText } from "../organize/timed-text";
import styles from "./linked-text.module.css";
import { linkLabel, linkParts } from "./links";

/** A description as written, whose addresses open in the browser and whose times seek. */
export function LinkedText(props: {
  text: string;
  /** Seconds the video lasts. A later time is no place in it. */
  length?: number;
  onOpen: (url: string) => void;
  onSeek: (seconds: number) => void;
  /** Nothing plays that could seek. */
  still?: boolean;
}) {
  return (
    <For each={linkParts(props.text)}>
      {(part) => (
        <Show
          when={part.url}
          fallback={
            <TimedText
              text={part.text}
              length={props.length}
              disabled={props.still}
              onSeek={props.onSeek}
            />
          }
        >
          {(url) => (
            <a
              class={styles.link}
              href={url()}
              draggable="false"
              onClick={(event) => {
                event.preventDefault();
                props.onOpen(url());
              }}
            >
              {linkLabel(url())}
            </a>
          )}
        </Show>
      )}
    </For>
  );
}
