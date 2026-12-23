import {
  Menu as MenuRoot,
  MenuCheckboxItem,
  MenuContent,
  MenuContextTrigger,
  MenuGroup as BaseGroup,
  MenuGroupLabel,
  MenuItem as BaseItem,
  MenuItemIndicator,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator as BaseSeparator,
  MenuSub as BaseSub,
  MenuSubContent,
  MenuSubTrigger,
  MenuTrigger,
} from "@ui-sdk/solid/menu";
import type { JSX } from "@solidjs/web";
import { For, Show, type ComponentProps } from "solid-js";
import { Button } from "./button";
import { Icon, type IconName } from "./icon";
import styles from "./menu.module.css";
import { passToTrigger } from "./popups";

export type Trigger = ComponentProps<typeof MenuTrigger>["render"];

/** A submenu opens the moment the pointer is on it. */
const SUB_DELAY = 0;

export function Menu(props: { trigger: Trigger; align?: "start" | "end"; children: JSX.Element }) {
  return (
    <MenuRoot delay={SUB_DELAY} onOpenChange={passToTrigger}>
      <MenuTrigger render={props.trigger} />
      <MenuContent class={styles.menu} align={props.align ?? "start"} sideOffset={4}>
        <div class={styles.list}>{props.children}</div>
      </MenuContent>
    </MenuRoot>
  );
}

/** Opens `menu` on a right click inside what `render` returns, which has to hold the content. */
export function ContextMenu(props: {
  menu: JSX.Element;
  disabled?: boolean;
  render: (trigger: JSX.HTMLAttributes<HTMLLIElement>, content: JSX.Element) => JSX.Element;
}) {
  const content = () => (
    <MenuContent class={styles.menu}>
      <div class={styles.list}>{props.menu}</div>
    </MenuContent>
  );
  return (
    <MenuRoot delay={SUB_DELAY} onOpenChange={passToTrigger}>
      <MenuContextTrigger
        disabled={props.disabled}
        render={(trigger) => props.render(trigger, content())}
      />
    </MenuRoot>
  );
}

export function MenuItem(props: {
  icon?: IconName;
  danger?: boolean;
  disabled?: boolean;
  onSelect?: () => void;
  children: JSX.Element;
}) {
  return (
    <BaseItem
      class={styles.item}
      data-tone={props.danger ? "danger" : undefined}
      disabled={props.disabled}
      onSelect={() => {
        // A returned promise would keep the menu open until it settles.
        props.onSelect?.();
      }}
    >
      <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
      {props.children}
    </BaseItem>
  );
}

export function MenuSub(props: {
  icon?: IconName;
  label: string;
  disabled?: boolean;
  children: JSX.Element;
}) {
  return (
    <BaseSub delay={SUB_DELAY}>
      <MenuSubTrigger class={styles.item} disabled={props.disabled}>
        <Show when={props.icon}>{(icon) => <Icon name={icon()} />}</Show>
        {props.label}
        <span class={styles.end}>
          <Icon name="chevronRight" />
        </span>
      </MenuSubTrigger>
      <MenuSubContent class={styles.menu} sideOffset={4}>
        <div class={styles.list}>{props.children}</div>
      </MenuSubContent>
    </BaseSub>
  );
}

export function MenuRadio<T extends string>(props: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <MenuRadioGroup value={props.value} onValueChange={(value) => props.onChange(value as T)}>
      <For each={props.options}>
        {(option) => (
          <MenuRadioItem class={styles.item} value={option.value} closeOnSelect>
            {option.label}
            <MenuItemIndicator class={styles.end}>
              <Icon name="check" />
            </MenuItemIndicator>
          </MenuRadioItem>
        )}
      </For>
    </MenuRadioGroup>
  );
}

/** A floating button that shows the chosen option and opens the others. */
export function ChoiceMenu<T extends string>(props: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <Menu
      trigger={(trigger) => (
        <Button {...trigger} variant="float" size="lg" trailingIcon="chevronDown">
          <span class={styles.chosen}>
            {props.options.find((option) => option.value === props.value)?.label}
          </span>
        </Button>
      )}
    >
      <MenuRadio value={props.value} options={props.options} onChange={props.onChange} />
    </Menu>
  );
}

export function MenuCheckbox(props: {
  label: string;
  /** Sits before the mark, such as a number of videos. */
  value?: string;
  checked: boolean;
  closeOnSelect?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <MenuCheckboxItem
      class={styles.item}
      value={props.label}
      checked={props.checked}
      closeOnSelect={props.closeOnSelect}
      onCheckedChange={(checked) => props.onChange(checked)}
    >
      {props.label}
      <span class={styles.end}>
        <span class={styles.value}>{props.value}</span>
        <span class={styles.mark}>
          <MenuItemIndicator>
            <Icon name="check" />
          </MenuItemIndicator>
        </span>
      </span>
    </MenuCheckboxItem>
  );
}

export function MenuGroup(props: {
  label: string;
  /** Clears what the group chooses. Leave it out while nothing is chosen. */
  onReset?: () => void;
  children: JSX.Element;
}) {
  return (
    <BaseGroup>
      <div class={styles.label}>
        <MenuGroupLabel>{props.label}</MenuGroupLabel>
        <Show when={props.onReset}>
          <BaseItem
            class={styles.reset}
            aria-label={`${props.label} 초기화`}
            closeOnSelect={false}
            onSelect={() => props.onReset?.()}
          >
            <Icon name="reset" size={14} />
          </BaseItem>
        </Show>
      </div>
      {props.children}
    </BaseGroup>
  );
}

export function MenuSeparator() {
  return <BaseSeparator class={styles.separator} />;
}
