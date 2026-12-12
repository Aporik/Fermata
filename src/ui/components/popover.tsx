import {
  Popover as PopoverRoot,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@ui-sdk/solid/popover";
import type { JSX } from "@solidjs/web";
import type { ComponentProps } from "solid-js";
import styles from "./popover.module.css";

export function Popover(props: {
  trigger: ComponentProps<typeof PopoverTrigger>["render"];
  title: string;
  align?: "start" | "end";
  children: JSX.Element;
}) {
  return (
    <PopoverRoot>
      <PopoverTrigger render={props.trigger} />
      <PopoverContent class={styles.popover} align={props.align ?? "start"} sideOffset={6}>
        <div class={styles.body}>
          <PopoverTitle class={styles.title}>{props.title}</PopoverTitle>
          {props.children}
        </div>
      </PopoverContent>
    </PopoverRoot>
  );
}
