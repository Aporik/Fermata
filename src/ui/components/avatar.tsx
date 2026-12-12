import { Avatar as AvatarRoot, AvatarFallback, AvatarImage } from "@ui-sdk/solid/avatar";
import { Show } from "solid-js";
import styles from "./avatar.module.css";

/** Decorative. Put the name next to it as text, or label the control around it. */
export function Avatar(props: {
  name: string;
  image?: string;
  size: "xs" | "sm" | "md" | "lg" | "xl";
}) {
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

function hue(name: string) {
  let hash = 0;
  for (const char of name) hash = (hash * 31 + char.codePointAt(0)!) % 360;
  return hash;
}
