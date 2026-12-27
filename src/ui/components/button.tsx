import { Button as BaseButton, type ButtonProps as BaseProps } from "@ui-sdk/solid/button";
import type { JSX } from "@solidjs/web";
import { omit, Show, type ComponentProps } from "solid-js";
import styles from "./button.module.css";
import { Icon, type IconName } from "./icon";
import { Tooltip } from "./tooltip";

interface Look {
  /** `float` looks like `secondary` until its sticky bar is stuck, then turns into glass. */
  variant?: "primary" | "secondary" | "outline" | "ghost" | "danger" | "float" | "glass";
  /** `xs` only fits an icon, inside a chip. */
  size?: "xs" | "sm" | "md" | "lg";
}

export function Button(
  props: Omit<BaseProps, "class" | "style" | "children"> &
    Look & {
      icon?: IconName;
      trailingIcon?: IconName;
      /** How many things the button opens. */
      count?: number;
      children: JSX.Element;
    },
) {
  const rest = omit(props, "variant", "size", "icon", "trailingIcon", "count", "children");
  return (
    <BaseButton
      pendingAnnouncement="처리 중"
      {...rest}
      class={styles.button}
      data-variant={props.variant ?? "secondary"}
      data-size={props.size ?? "md"}
      data-tone={props.variant === "danger" ? "danger" : undefined}
    >
      <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
      {props.children}
      <Show when={props.count !== undefined}>
        <span class={styles.count}>{props.count}</span>
      </Show>
      <Show when={props.trailingIcon}>{(icon) => <Icon name={icon()} />}</Show>
    </BaseButton>
  );
}

export function IconButton(
  props: Omit<ComponentProps<typeof Tooltip>, "class" | "style" | "children" | "render"> &
    Look & {
      icon: IconName;
      /** A filled shape looks larger than a line icon of the same size. */
      iconSize?: number;
      shape?: "circle" | "tall" | "tool" | "player";
      /** Marks that what the button controls is switched on, such as a filter. */
      active?: boolean;
      /** What the tooltip says in place of the label, such as why it does not work now. */
      hint?: string;
    },
) {
  const rest = omit(
    props,
    "variant",
    "size",
    "icon",
    "iconSize",
    "shape",
    "active",
    "disabled",
    "hint",
  );
  const button = (trigger: JSX.IntrinsicElements["button"]) => (
    <button
      {...trigger}
      type="button"
      disabled={props.disabled}
      class={styles.button}
      data-variant={props.variant ?? "ghost"}
      data-size={props.size ?? "md"}
      data-shape={props.shape ?? "circle"}
      data-active={props.active ? "" : undefined}
      data-tone={props.active ? "info" : props.variant === "danger" ? "danger" : undefined}
      aria-label={props.label}
    >
      <Icon
        name={props.icon}
        // An odd size would leave half a pixel on each side, as every button is an even one.
        size={props.iconSize ?? (props.size === "xs" ? 14 : props.shape === "player" ? 20 : 16)}
      />
    </button>
  );
  return (
    <Show
      when={props.disabled}
      fallback={<Tooltip {...rest} label={props.hint ?? props.label} render={button} />}
    >
      <Tooltip
        label={props.hint ?? props.label}
        keys={props.keys}
        side={props.side}
        render={(trigger) => (
          <span {...trigger} class={styles.disabledTrigger}>
            {button({})}
          </span>
        )}
      />
    </Show>
  );
}

/** Holds the place of a button with these words, or of an icon button without any. */
export function ButtonPlace(props: {
  icon?: IconName;
  size?: Look["size"];
  shape?: "circle" | "tall";
  children?: JSX.Element;
}) {
  return (
    <span
      class={[styles.button, styles.place]}
      data-variant="secondary"
      data-size={props.size ?? "md"}
      data-shape={props.children ? undefined : (props.shape ?? "circle")}
      aria-hidden="true"
    >
      <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
      {props.children}
    </span>
  );
}
