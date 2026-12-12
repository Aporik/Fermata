import { TabsIndicator, TabsList, TabsTab } from "@ui-sdk/solid/tabs";
import { For } from "solid-js";
import styles from "./line-tabs.module.css";

/** Render it inside UI SDK's `Tabs`. */
export function LineTabs(props: { label: string; tabs: { value: string; label: string }[] }) {
  return (
    <TabsList class={styles.list} aria-label={props.label}>
      <For each={props.tabs}>
        {(tab) => (
          <TabsTab class={styles.tab} value={tab.value}>
            {tab.label}
          </TabsTab>
        )}
      </For>
      <TabsIndicator class={styles.line} />
    </TabsList>
  );
}
