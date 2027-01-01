import { Checkbox, CheckboxIndicator } from "@ui-sdk/solid/checkbox";
import {
  Popover as PopoverRoot,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@ui-sdk/solid/popover";
import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/solid/radio";
import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createSignal,
  flush,
  For,
  onSettled,
  Show,
  type ComponentProps,
} from "solid-js";
import { IconButton } from "./button";
import { Icon, type IconName } from "./icon";
import styles from "./popover.module.css";
import { NameForm } from "./name-form";
import { SwitchControl } from "./switch";

/**
 * Places the open popover for its new size. The library does so a frame late unless something else
 * moved, and one above its anchor would leave it for that frame.
 */
export function followSize() {
  window.visualViewport?.dispatchEvent(new Event("scroll"));
}

/**
 * Holds one page at a time. To open another page, change `title` and the children, and pass
 * `onBack`. Going back returns the focus to the `PopoverItem` labeled like the page it leaves.
 * `title` also names the page. Another page is there at once, as a submenu is.
 */
export function Popover(props: {
  /** Leave it out when `open` controls the popover. */
  trigger?: ComponentProps<typeof PopoverTrigger>["render"];
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  title: string;
  /**
   * `caption` labels a list, `heading` stands above a line. `hidden` is only read aloud. A page with
   * `onBack` always has a heading.
   */
  titleLook?: "caption" | "heading" | "hidden";
  onBack?: () => void;
  /** Sits beside the title. */
  action?: JSX.Element;
  side?: "top" | "bottom";
  align?: "start" | "end";
  /** Takes the place of the trigger as what the popover lines up with. */
  anchor?: Element;
  sideOffset?: number;
  /** Fills the width of the anchor. */
  wide?: boolean;
  children: JSX.Element;
}) {
  let body: HTMLElement | undefined;
  const look = () => (props.onBack ? "heading" : (props.titleLook ?? "caption"));

  createEffect(
    () => props.title,
    (title, before) => {
      if (before !== undefined && title !== before) followSize();
    },
  );

  function back() {
    const left = props.title;
    props.onBack?.();
    flush();
    const items = [...(body?.querySelectorAll<HTMLElement>("[data-page]") ?? [])];
    (items.find((item) => item.dataset.page === left) ?? items[0])?.focus();
  }

  return (
    <PopoverRoot open={props.open} onOpenChange={props.onOpenChange}>
      <Show when={props.trigger}>
        <PopoverTrigger render={props.trigger} />
      </Show>
      <PopoverContent
        class={styles.popover}
        data-wide={props.wide ? "" : undefined}
        side={props.side ?? "bottom"}
        align={props.align ?? "start"}
        anchor={props.anchor}
        sideOffset={props.sideOffset ?? 6}
      >
        <div class={styles.body} ref={(element) => (body = element)}>
          <header class={styles.header} data-look={look()}>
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

/** Opens another page of the popover, or acts at once with `last`. */
export function PopoverItem(props: {
  icon?: IconName;
  label: string;
  value?: string;
  /** Marks the item as the current choice. */
  checked?: boolean;
  last?: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      class={styles.item}
      data-page={props.last ? undefined : props.label}
      aria-current={props.checked ? "true" : undefined}
      onClick={() => props.onSelect()}
    >
      <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
      <span class={styles.name}>{props.label}</span>
      <span class={styles.value}>
        <Show when={props.checked}>
          <Icon name="check" size={14} />
        </Show>
        {props.value}
      </span>
      <Show when={!props.last}>
        <Icon name="chevronRight" />
      </Show>
    </button>
  );
}

export function PopoverSeparator() {
  return <hr class={styles.separator} />;
}

/** Takes effect at once, so the popover needs no button to save. */
export function PopoverCheck(props: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label class={styles.item}>
      <Checkbox
        class={styles.box}
        checked={props.checked}
        onCheckedChange={(checked) => props.onChange(checked === true)}
      >
        <CheckboxIndicator>
          <Icon name="check" size={14} />
        </CheckboxIndicator>
      </Checkbox>
      <span class={styles.name}>{props.label}</span>
    </label>
  );
}

/** Takes effect at once. A press anywhere on its row switches it. */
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

/** The last row of a list that can grow. It turns into a name field in place. */
export function PopoverNew(props: {
  label: string;
  placeholder: string;
  submitLabel: string;
  onSubmit: (name: string) => void;
}) {
  const [naming, setNaming] = createSignal(false);
  let row: HTMLButtonElement | undefined;
  return (
    <Show
      when={naming()}
      fallback={
        <button
          ref={(element) => (row = element)}
          type="button"
          class={styles.item}
          onClick={() => setNaming(true)}
        >
          <Icon name="add" />
          <span class={styles.name}>{props.label}</span>
        </button>
      }
    >
      <NameForm
        focused
        label={props.label}
        placeholder={props.placeholder}
        submitLabel={props.submitLabel}
        onSubmit={(name) => {
          setNaming(false);
          flush();
          // The field that had the focus is gone.
          row?.focus();
          props.onSubmit(name);
        }}
      />
    </Show>
  );
}

export function PopoverRadio<T extends string>(props: {
  label: string;
  /** `undefined` while none of them is chosen. */
  value: T | undefined;
  options: { value: T; label: string }[];
  /** `passing` tells that an arrow key came by, which can go on to the next option. */
  onChange: (value: T, passing: boolean) => void;
}) {
  return (
    <RadioGroup
      aria-label={props.label}
      value={props.value ?? null}
      onValueChange={(value, details) =>
        value && props.onChange(value as T, details.reason === "list-navigation")
      }
    >
      <For each={props.options}>
        {(option) => (
          <Radio class={styles.item} value={option.value}>
            <span class={styles.mark}>
              <RadioIndicator>
                <Icon name="check" />
              </RadioIndicator>
            </span>
            <span class={styles.name}>{option.label}</span>
          </Radio>
        )}
      </For>
    </RadioGroup>
  );
}
