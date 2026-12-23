import { TabsIndicator, TabsList, TabsTab } from "@ui-sdk/solid/tabs";
import { For, Show } from "solid-js";
import { Bar } from "./skeleton";
import skeleton from "./skeleton.module.css";
import styles from "./line-tabs.module.css";

/** Render it inside UI SDK's `Tabs`. A count of `null` is still being read. */
export function LineTabs(props: {
  label: string;
  tabs: { value: string; label: string; count?: number | null }[];
}) {
  return (
    <TabsList class={styles.list} aria-label={props.label}>
      <For each={props.tabs} keyed={(tab) => tab.value}>
        {(tab) => (
          <TabsTab class={styles.tab} value={tab().value}>
            {tab().label}
            <Show when={tab().count !== undefined}>
              <span class={[styles.count, { [skeleton.place]: tab().count === null }]}>
                {tab().count ?? <Bar width="1ch" />}
              </span>
            </Show>
          </TabsTab>
        )}
      </For>
      <TabsIndicator class={styles.line} />
    </TabsList>
  );
}
