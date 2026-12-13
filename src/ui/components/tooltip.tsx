import { Tooltip as TooltipRoot, TooltipContent, TooltipTrigger } from "@ui-sdk/solid/tooltip";
import { omit, Show, type ComponentProps } from "solid-js";
import { Kbd } from "./kbd";
import styles from "./tooltip.module.css";

type TooltipProps = ComponentProps<typeof TooltipTrigger> & {
  label: string;
  keys?: string;
  side?: "top" | "right";
  disabled?: boolean;
};

/** Takes the trigger's own props, so it also wraps a trigger of a menu or a popover. */
export function Tooltip(props: TooltipProps) {
  const trigger = omit(props, "label", "keys", "side", "disabled");
  return (
    <TooltipRoot delay={350} disabled={props.disabled}>
      <TooltipTrigger {...trigger} />
      <TooltipContent class={styles.tooltip} side={props.side ?? "top"} sideOffset={6}>
        <span class={styles.body}>
          {props.label}
          <Show when={props.keys}>{(keys) => <Kbd>{keys()}</Kbd>}</Show>
        </span>
      </TooltipContent>
    </TooltipRoot>
  );
}
