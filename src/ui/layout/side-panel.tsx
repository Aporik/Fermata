import type { JSX } from "@solidjs/web";
import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, createSignal, Show } from "solid-js";
import { GlassTabs } from "../components/segmented";
import skeleton from "../components/skeleton.module.css";
import styles from "./side-panel.module.css";

/** A panel beside the player whose glass tabs float over the content that scrolls below them. */
export function SidePanel(props: {
  label: string;
  /** Leave it out until every tab is known, so that none moves the others as it comes. */
  tabs: { value: string; label: string }[] | undefined;
  value: string;
  onChange: (value: string) => void;
  /** Fills a frame that draws the border and the corners. */
  framed?: boolean;
  /** One `SidePanelTab` per tab. */
  children: JSX.Element;
}) {
  const names = createMemo(() => props.tabs?.map((tab) => tab.value).join() ?? "");
  /** The tab that the person last switched to, and the tabs there were. */
  const [switched, setSwitched] = createSignal<{ value: string; names: string }>();
  /** A tab that comes or goes, or one that opens by itself, moves the thumb at once. */
  const still = () => switched()?.value !== props.value || switched()?.names !== names();
  return (
    <aside
      class={styles.panel}
      data-framed={props.framed ? "" : undefined}
      aria-label={props.label}
    >
      <Tabs
        class={styles.tabs}
        value={props.value}
        onValueChange={(value) => {
          if (typeof value !== "string") return;
          setSwitched({ value, names: names() });
          props.onChange(value);
        }}
      >
        <Show when={props.tabs} fallback={<TabsPlace />}>
          {(tabs) => (
            // One tab leaves nothing to choose.
            <div class={styles.bar} hidden={tabs().length < 2}>
              <GlassTabs label={props.label} tabs={tabs()} still={still()} />
            </div>
          )}
        </Show>
        {props.children}
      </Tabs>
    </aside>
  );
}

const TabsPlace = () => <div class={[styles.bar, styles.tabsPlace, skeleton.place]} />;

/** Holds the place of a `SidePanel` whose tabs depend on what loads. The page beside it says so. */
export function SidePanelSkeleton(props: { children: JSX.Element }) {
  return (
    <aside class={styles.panel} aria-hidden="true">
      <TabsPlace />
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
  /** Below the tabs instead, where the end of the content has to stay clear, as in a chat. */
  top?: boolean;
  /** Spans the panel, for a field beside the buttons. */
  wide?: boolean;
  ref?: (element: HTMLDivElement) => void;
  children: JSX.Element;
}) {
  return (
    <div
      ref={props.ref}
      class={styles.actions}
      data-wide={props.wide ? "" : undefined}
      data-top={props.top ? "" : undefined}
    >
      {props.children}
    </div>
  );
}
