import type { JSX } from "@solidjs/web";
import type { ComponentProps } from "solid-js";
import { Thumbnail } from "../components/thumbnail";
import styles from "./video-card.module.css";

export function VideoCard(
  props: ComponentProps<typeof Thumbnail> & { title: string; meta: JSX.Element },
) {
  return (
    <li class={styles.card}>
      <div class={styles.thumbnail}>
        <Thumbnail badge={props.badge} />
      </div>
      <div class={styles.text}>
        <h2 class={styles.title}>{props.title}</h2>
        <div class={styles.meta}>{props.meta}</div>
      </div>
    </li>
  );
}
