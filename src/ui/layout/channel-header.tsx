import type { JSX } from "@solidjs/web";
import { Avatar } from "../components/avatar";
import styles from "./channel-header.module.css";

export function ChannelHeader(props: {
  name: string;
  image?: string;
  meta: JSX.Element;
  actions: JSX.Element;
}) {
  return (
    <div class={styles.container}>
      <header class={styles.header}>
        <Avatar name={props.name} image={props.image} size="xl" />
        <div class={styles.text}>
          <h1 class={styles.name}>{props.name}</h1>
          <div class={styles.meta}>{props.meta}</div>
          <div class={styles.actions}>{props.actions}</div>
        </div>
      </header>
    </div>
  );
}
