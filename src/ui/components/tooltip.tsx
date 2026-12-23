import type { JSX } from "@solidjs/web";
import {
  createTooltipController,
  Tooltip as TooltipRoot,
  TooltipContent,
  TooltipTrigger,
} from "@ui-sdk/solid/tooltip";
import { omit, Show, type ComponentProps } from "solid-js";
import { Kbd } from "./kbd";
import { yieldToPopup } from "./popups";
import styles from "./tooltip.module.css";

type TooltipProps = ComponentProps<typeof TooltipTrigger> & {
  label: string;
  keys?: string;
  side?: "top" | "right";
  disabled?: boolean;
  /** A press shows it too, for a button that only tells something. */
  toggleable?: boolean;
};

const DELAY_MS = 350;

/** Takes the trigger's own props, so it also wraps a trigger of a menu or a popover. */
export function Tooltip(props: TooltipProps) {
  const trigger = omit(props, "label", "keys", "side", "disabled", "toggleable");
  return (
    <TooltipRoot
      delay={DELAY_MS}
      disabled={props.disabled}
      toggleable={props.toggleable}
      onOpenChange={yieldToPopup}
    >
      <TooltipTrigger {...trigger} />
      <TooltipContent class={styles.tooltip} side={props.side ?? "top"} sideOffset={6}>
        <span class={styles.body}>
          <span class={styles.label}>{props.label}</span>
          <Show when={props.keys}>{(keys) => <Kbd>{keys()}</Kbd>}</Show>
        </span>
      </TooltipContent>
    </TooltipRoot>
  );
}

/** One tooltip for the rows of a long list, each of which passes its own text. */
export const createSharedTooltip = () => createTooltipController<string>();

export type SharedTooltip = ReturnType<typeof createSharedTooltip>;

/** Stands once beside the list. */
export function SharedTooltipContent(props: { tooltip: SharedTooltip }) {
  return (
    <TooltipRoot
      controller={props.tooltip}
      type="description"
      delay={DELAY_MS}
      onOpenChange={yieldToPopup}
    >
      <TooltipContent<string> class={styles.tooltip} sideOffset={6}>
        {(state) => (
          <span class={styles.body}>
            <span class={styles.label}>{state.payload}</span>
          </span>
        )}
      </TooltipContent>
    </TooltipRoot>
  );
}

/** Text in a row that shows `label` while the pointer rests on it. */
export function SharedTooltipText(props: {
  tooltip: SharedTooltip;
  label: string;
  children: JSX.Element;
}) {
  return (
    <TooltipTrigger
      controller={props.tooltip}
      payload={props.label}
      render={(trigger) => <span {...trigger}>{props.children}</span>}
    />
  );
}
