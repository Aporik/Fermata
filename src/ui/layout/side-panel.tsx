import type { JSX } from "@solidjs/web";
import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { GlassTabs } from "../components/segmented";
import skeleton from "../components/skeleton.module.css";
import styles from "./side-panel.module.css";

/** A panel beside the player whose glass tabs float over the content that scrolls below them. */
export function SidePanel(props: {
  label: string;
  tabs: { value: string; label: string }[];
  value: string;
  onChange: (value: string) => void;
  /** One `SidePanelTab` per tab. */
  children: JSX.Element;
}) {
  return (
    <aside class={styles.panel} aria-label={props.label}>
      <Tabs
        class={styles.tabs}
        value={props.value}
        onValueChange={(value) => {
          if (typeof value === "string") props.onChange(value);
        }}
      >
        {/* One tab leaves nothing to choose. */}
        <div class={styles.bar} hidden={props.tabs.length < 2}>
          <GlassTabs label={props.label} tabs={props.tabs} />
        </div>
        {props.children}
      </Tabs>
    </aside>
  );
}

/** Holds the place of a `SidePanel` whose tabs depend on what loads. The page beside it says so. */
export function SidePanelSkeleton(props: { children: JSX.Element }) {
  return (
    <aside class={styles.panel} aria-hidden="true">
      <div class={[styles.bar, styles.tabsPlace, skeleton.place]} />
      <div class={styles.scroll}>{props.children}</div>
    </aside>
  );
}

/** The content of one tab, which scrolls under the tabs and the floating buttons. */
export function SidePanelTab(props: {
  value: string;
  /** Stays in the page while hidden, such as for its keyboard shortcuts. */
  keepMounted?: boolean;
  ref?: (element: HTMLDivElement) => void;
  onScroll?: () => void;
  children: JSX.Element;
}) {
  return (
    <TabsPanel
      class={styles.scroll}
      value={props.value}
      keepMounted={props.keepMounted}
      ref={props.ref}
      onScroll={props.onScroll}
    >
      {props.children}
    </TabsPanel>
  );
}

/** Floating buttons at the bottom of a tab, which work on its content. */
export function SidePanelActions(props: {
  /** Spans the panel, for a field beside the buttons. */
  wide?: boolean;
  ref?: (element: HTMLDivElement) => void;
  children: JSX.Element;
}) {
  return (
    <div ref={props.ref} class={styles.actions} data-wide={props.wide ? "" : undefined}>
      {props.children}
    </div>
  );
}
