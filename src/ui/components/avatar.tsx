import { Avatar as AvatarRoot, AvatarFallback, AvatarImage } from "@ui-sdk/solid/avatar";
import { Show } from "solid-js";
import styles from "./avatar.module.css";
import { Icon, type IconName } from "./icon";

type Size = "xs" | "sm" | "md" | "lg" | "xl";

/** Decorative. Put the name next to it as text, or label the control around it. */
export function Avatar(props: { name: string; image?: string; size: Size }) {
  return (
    <AvatarRoot
      class={styles.avatar}
      data-size={props.size}
      style={{ "--hue": hue(props.name) }}
      aria-hidden="true"
    >
      <Show when={props.image}>{(image) => <AvatarImage src={image()} alt="" />}</Show>
      <AvatarFallback>{Array.from(props.name)[0]}</AvatarFallback>
    </AvatarRoot>
  );
}

/** Holds the place of an `Avatar`. */
export function AvatarPlace(props: {
  size: Size;
  /** Stands for whoever is not known, where none is about to load. */
  icon?: IconName;
}) {
  return (
    <span class={[styles.avatar, styles.place]} data-size={props.size} aria-hidden="true">
      <Show when={props.icon}>{(icon) => <Icon name={icon()} size="var(--place-icon)" />}</Show>
    </span>
  );
}

function hue(name: string) {
  let hash = 0;
  for (const char of name) hash = (hash * 31 + char.codePointAt(0)!) % 360;
  return hash;
}
