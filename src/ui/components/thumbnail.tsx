import type { JSX } from "@solidjs/web";
import { onCleanup, Show } from "solid-js";
import { createImageRecovery } from "../image-recovery";
import { Icon } from "./icon";
import { statuses, type Status } from "./status";
import styles from "./thumbnail.module.css";

/** Fills the width of its wrapper. */
export function Thumbnail(props: {
  image?: string;
  shape?: "card" | "row" | "compact" | "hero" | "short";
  status?: Status;
  /** Bottom corner, such as the duration. */
  badge?: JSX.Element;
  /** Watched part, from 0 to 1. */
  watched?: number;
}) {
  return (
    <div class={styles.thumbnail} data-shape={props.shape ?? "card"}>
      <Show when={props.image}>{(image) => <Picture src={image()} />}</Show>
      <Show when={props.status && statuses[props.status]}>
        {(status) => (
          <span
            class={[styles.badge, styles.status]}
            data-tone={status().tone}
            data-solid={props.status === "live" ? "" : undefined}
          >
            <Icon name={status().icon} size={13} />
            {status().label}
          </span>
        )}
      </Show>
      <Show when={props.badge}>
        {(badge) => <span class={[styles.badge, styles.corner]}>{badge()}</span>}
      </Show>
      <Show when={props.watched}>
        {(watched) => (
          <span class={styles.watched} data-tone="live">
            <span style={{ width: `${watched() * 100}%` }} />
          </span>
        )}
      </Show>
    </div>
  );
}

function Picture(props: { src: string }) {
  const recovery = createImageRecovery();
  onCleanup(() => recovery.dispose());
  return <img ref={recovery.attach} src={props.src} alt="" loading="lazy" draggable="false" />;
}
