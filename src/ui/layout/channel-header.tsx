import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import { Avatar, AvatarPlace } from "../components/avatar";
import { Bar } from "../components/skeleton";
import skeleton from "../components/skeleton.module.css";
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

/** Holds the place of a `ChannelHeader`, with the name and picture where they are known. */
export function ChannelHeaderSkeleton(props: {
  name?: string;
  image?: string;
  /** The places of its buttons. */
  actions: JSX.Element;
}) {
  return (
    <div class={styles.container}>
      <header class={styles.header}>
        <Show
          when={props.name}
          fallback={
            <div class={skeleton.place}>
              <AvatarPlace size="xl" />
            </div>
          }
        >
          {(name) => <Avatar name={name()} image={props.image} size="xl" />}
        </Show>
        <div class={styles.text}>
          <Show
            when={props.name}
            fallback={
              <div class={[styles.name, skeleton.place]}>
                <Bar width="220px" />
              </div>
            }
          >
            {(name) => <h1 class={styles.name}>{name()}</h1>}
          </Show>
          <div class={[styles.meta, skeleton.place]}>
            <Bar width="280px" />
          </div>
          <div class={[styles.actions, skeleton.place]}>{props.actions}</div>
        </div>
      </header>
    </div>
  );
}
