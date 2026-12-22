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
import { passToTrigger } from "./popups";
import { Bar } from "./skeleton";
import styles from "./select.module.css";

export function Select<T extends string>(props: {
  label: string;
  value: T;
  options: { value: T; label: string }[];
  disabled?: boolean;
  /** Only reads the label aloud, for a column that already has a heading. */
  labelHidden?: boolean;
  /** Leaves out the fill, for a bar that is a surface already. */
  bare?: boolean;
  onChange: (value: T) => void;
}) {
  return (
    <div class={styles.field}>
      <SelectRoot
        items={props.options}
        value={props.value}
        onValueChange={(value) => value && props.onChange(value as T)}
        disabled={props.disabled}
        onOpenChange={passToTrigger}
      >
        <SelectLabel class={props.labelHidden ? styles.hidden : undefined}>
          {props.label}
        </SelectLabel>
        <SelectTrigger class={styles.trigger} data-bare={props.bare ? "" : undefined}>
          <SelectValue class={styles.value} />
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

/** Holds the place of a `Select` whose options are still being read. */
export function SelectPlace(props: { label?: string }) {
  return (
    <div class={styles.field}>
      {props.label}
      <span class={styles.trigger}>
        <Bar width="96px" />
      </span>
    </div>
  );
}
