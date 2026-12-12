import {
  Popover as PopoverRoot,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@ui-sdk/solid/popover";
import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/solid/radio";
import type { JSX } from "@solidjs/web";
import { flush, For, onSettled, Show, type ComponentProps } from "solid-js";
import { IconButton } from "./button";
import { Icon, type IconName } from "./icon";
import styles from "./popover.module.css";
import { SwitchControl } from "./switch";

/**
 * Holds one page at a time. To open another page, change `title` and the children, and pass
 * `onBack`. Going back returns the focus to the `PopoverItem` labeled like the page it leaves.
 */
export function Popover(props: {
  /** Leave it out when `open` controls the popover. */
  trigger?: ComponentProps<typeof PopoverTrigger>["render"];
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  title: string;
  onBack?: () => void;
  /** Sits beside the title. */
  action?: JSX.Element;
  side?: "top" | "bottom";
  align?: "start" | "end";
  /** Takes the place of the trigger as what the popover lines up with. */
  anchor?: Element;
  sideOffset?: number;
  children: JSX.Element;
}) {
  let body: HTMLDivElement | undefined;

  function back() {
    const left = props.title;
    props.onBack?.();
    flush();
    const items = [...(body?.querySelectorAll<HTMLElement>("[data-page]") ?? [])];
    (items.find((item) => item.dataset.page === left) ?? items[0])?.focus();
  }

  return (
    <PopoverRoot open={props.open} onOpenChange={(open) => props.onOpenChange?.(open)}>
      <Show when={props.trigger}>
        <PopoverTrigger render={props.trigger} />
      </Show>
      <PopoverContent
        class={styles.popover}
        side={props.side ?? "bottom"}
        align={props.align ?? "start"}
        anchor={props.anchor}
        sideOffset={props.sideOffset ?? 6}
      >
        <div class={styles.body} ref={(element) => (body = element)}>
          <header class={styles.header} data-page-open={props.onBack ? "" : undefined}>
            <Show when={props.onBack}>
              <BackButton onClick={back} />
            </Show>
            <PopoverTitle class={styles.title}>{props.title}</PopoverTitle>
            {props.action}
          </header>
          {props.children}
        </div>
      </PopoverContent>
    </PopoverRoot>
  );
}

function BackButton(props: { onClick: () => void }) {
  let button: HTMLElement | undefined;
  onSettled(() => button?.focus());
  return (
    <IconButton
      ref={(element: HTMLElement) => (button = element)}
      icon="chevronLeft"
      label="뒤로"
      size="sm"
      onClick={() => props.onClick()}
    />
  );
}

/** Opens another page of the popover. */
export function PopoverItem(props: {
  icon?: IconName;
  label: string;
  value?: string;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      class={styles.item}
      data-page={props.label}
      onClick={() => props.onSelect()}
    >
      <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
      <span class={styles.name}>{props.label}</span>
      <span class={styles.value}>{props.value}</span>
      <Icon name="chevronRight" />
    </button>
  );
}

export function PopoverSwitch(props: {
  icon?: IconName;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label class={styles.item}>
      <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
      <span class={styles.name}>{props.label}</span>
      <SwitchControl checked={props.checked} onChange={props.onChange} />
    </label>
  );
}

export function PopoverRadio<T extends string>(props: {
  label: string;
  value: T;
  options: { value: T; label: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <RadioGroup
      aria-label={props.label}
      value={props.value}
      onValueChange={(value) => value && props.onChange(value as T)}
    >
      <For each={props.options}>
        {(option) => (
          <Radio class={styles.item} value={option.value}>
            <span class={styles.name}>{option.label}</span>
            <RadioIndicator>
              <Icon name="check" />
            </RadioIndicator>
          </Radio>
        )}
      </For>
    </RadioGroup>
  );
}
