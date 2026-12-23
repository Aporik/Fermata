import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/solid/segmented-control";
import { TabsIndicator, TabsList, TabsTab } from "@ui-sdk/solid/tabs";
import { For, Show } from "solid-js";
import { Icon, type IconName } from "./icon";
import styles from "./segmented.module.css";

export interface Option<T extends string> {
  value: T;
  label: string;
  icon?: IconName;
  /** Nothing to choose it for now. */
  disabled?: boolean;
}

export function Segmented<T extends string>(props: {
  label: string;
  value: T;
  options: Option<T>[];
  onChange: (value: T) => void;
  /** The last change still runs. It keeps the focus and takes no other. */
  busy?: boolean;
  /** Names the chosen option, for what leads to it. */
  id?: string;
}) {
  return (
    <SegmentedControl
      class={styles.track}
      aria-label={props.label}
      value={props.value}
      readOnly={props.busy}
      onValueChange={(value) => value && props.onChange(value as T)}
    >
      <SegmentedControlIndicator class={styles.thumb} />
      <For each={props.options}>
        {(option) => (
          <SegmentedControlItem
            class={styles.item}
            id={option.value === props.value ? props.id : undefined}
            value={option.value}
            disabled={option.disabled}
            aria-label={option.label}
          >
            <Show when={option.icon}>{(icon) => <Icon name={icon()} size={14} />}</Show>
            <span>{option.label}</span>
          </SegmentedControlItem>
        )}
      </For>
    </SegmentedControl>
  );
}

/** A tab list for content that scrolls below it. Render it inside UI SDK's `Tabs`. */
export function GlassTabs(props: {
  label: string;
  tabs: Option<string>[];
  /** The thumb takes its place at once, as where the person did not switch the tab. */
  still?: boolean;
}) {
  return (
    <TabsList class={styles.glass} aria-label={props.label}>
      <For each={props.tabs} keyed={(tab) => tab.value}>
        {(tab) => (
          <TabsTab class={styles.item} value={tab().value}>
            {tab().label}
          </TabsTab>
        )}
      </For>
      <TabsIndicator class={styles.glassThumb} data-still={props.still ? "" : undefined} />
    </TabsList>
  );
}
