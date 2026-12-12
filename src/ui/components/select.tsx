import {
  Select as SelectRoot,
  SelectContent,
  SelectItem,
  SelectItemIndicator,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from "@ui-sdk/solid/select";
import { For } from "solid-js";
import { Icon } from "./icon";
import menu from "./menu.module.css";
import styles from "./select.module.css";

export function Select<T extends string>(props: {
  label: string;
  value: T;
  options: { value: T; label: string }[];
  disabled?: boolean;
  onChange: (value: T) => void;
}) {
  return (
    <div class={styles.field}>
      <SelectRoot
        items={props.options}
        value={props.value}
        onValueChange={(value) => value && props.onChange(value as T)}
        disabled={props.disabled}
      >
        <SelectLabel>{props.label}</SelectLabel>
        <SelectTrigger class={styles.trigger}>
          <SelectValue />
          <Icon name="chevronDown" />
        </SelectTrigger>
        <SelectContent class={menu.menu} align="start" sideOffset={4}>
          <div class={menu.list}>
            <For each={props.options}>
              {(option) => (
                <SelectItem class={menu.item} value={option.value}>
                  {option.label}
                  <SelectItemIndicator class={menu.end}>
                    <Icon name="check" />
                  </SelectItemIndicator>
                </SelectItem>
              )}
            </For>
          </div>
        </SelectContent>
      </SelectRoot>
    </div>
  );
}
