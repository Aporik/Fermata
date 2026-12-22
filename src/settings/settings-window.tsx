import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogTitle,
} from "@ui-sdk/solid/dialog";
import { Tabs, TabsList, TabsPanel, TabsTab } from "@ui-sdk/solid/tabs";
import { createEffect, For, merge, onSettled, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import type { LiveSource } from "../live/source";
import { IconButton } from "../ui/components/button";
import dialog from "../ui/components/dialog.module.css";
import { Icon } from "../ui/components/icon";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { categories, statusOf, type CategoryStatus } from "./categories";
import { createModels } from "./models";
import { pointAt } from "./point-at";
import styles from "./settings-window.module.css";
import type { SettingsApp, SettingsState } from "./state";
import { categoryIds, type Settings } from "./target";
import { createTrash } from "./trash";

/** The ID of the entry to Settings, which takes the focus when what led there is gone. */
export const SETTINGS_ENTRY = "settings-entry";

/** A dialog other than Settings waits for an answer. */
const QUESTION =
  ":is([role='dialog'], [role='alertdialog'])[aria-modal='true']:not([data-settings])";

/** Settings over the app, which keeps its screen and plays on. */
export function SettingsWindow(
  props: SettingsApp & {
    settings: Settings;
    live: LiveSource;
    onTrashChanged: (restored: ItemId[]) => void;
  },
) {
  onSettled(() => {
    function toggle(event: KeyboardEvent) {
      if (event.code !== "Comma" || !event.ctrlKey) return;
      if (event.altKey || event.shiftKey || event.metaKey || event.repeat) return;
      event.preventDefault();
      if (document.querySelector(QUESTION)) return;
      if (props.settings.opened()) props.settings.close({ still: true });
      else props.settings.open(undefined, { still: true });
    }
    window.addEventListener("keydown", toggle);
    return () => window.removeEventListener("keydown", toggle);
  });
  createEffect(
    () => (props.settings.opened() ? props.settings.target().control : undefined),
    (control) => (control ? pointAt(control) : undefined),
  );
  const still = () => (props.settings.still() ? "" : undefined);
  function initialFocus() {
    const { category, control } = props.settings.target();
    return (
      (control && document.getElementById(control)) ??
      document.querySelector<HTMLElement>(`[data-category='${category}']`)
    );
  }
  function finalFocus() {
    if (!props.settings.orphaned()) return undefined;
    return document.getElementById(SETTINGS_ENTRY);
  }
  return (
    <Dialog
      open={props.settings.opened()}
      onOpenChange={(open) => {
        if (!open) props.settings.close();
      }}
    >
      <DialogBackdrop class={dialog.backdrop} data-still={still()} />
      <DialogContent
        class={styles.window}
        data-settings=""
        data-still={still()}
        initialFocus={initialFocus}
        finalFocus={finalFocus}
        render={(content) => (
          <Tabs
            {...content}
            orientation="vertical"
            // The UI SDK focuses the window once a focused control goes, such as the button of a
            // solved problem. The category keeps the keyboard where it was.
            onFocusIn={(event) => {
              if (event.target !== event.currentTarget) return;
              event.currentTarget
                .querySelector<HTMLElement>("[role='tabpanel']")
                ?.focus({ preventScroll: true });
            }}
            value={props.settings.target().category}
            onValueChange={(value) => {
              const category = categoryIds.find((id) => id === value);
              if (category) props.settings.show(category);
            }}
          >
            <Categories {...props} />
          </Tabs>
        )}
      />
    </Dialog>
  );
}

/** Mounts with the window, so models and the trash are read only while it is open. */
function Categories(
  props: SettingsApp & {
    settings: Settings;
    live: LiveSource;
    onTrashChanged: (restored: ItemId[]) => void;
  },
) {
  const state: SettingsState = merge(props, {
    summary: createModels("summary", () => props.downloads),
    translation: createModels("translation", () => props.downloads),
    trash: createTrash({
      source: () => props.live,
      onChanged: (restored) => props.onTrashChanged(restored),
    }),
  });
  return (
    <>
      <div class={styles.rail}>
        <DialogTitle class={styles.title}>설정</DialogTitle>
        <TabsList class={styles.list} aria-label="설정 분류">
          <For each={categoryIds}>
            {(id) => (
              <TabsTab class={styles.tab} value={id} data-category={id}>
                <Icon name={categories[id].icon} size={18} />
                <span class={styles.words}>
                  {categories[id].label}
                  <Status status={statusOf(id, state)} />
                </span>
              </TabsTab>
            )}
          </For>
        </TabsList>
      </div>
      <For each={categoryIds}>
        {(id) => {
          const { label, Pane } = categories[id];
          return (
            <TabsPanel class={styles.pane} value={id} tabindex={-1}>
              <h3 class={styles.head}>{label}</h3>
              <Pane state={state} />
            </TabsPanel>
          );
        }}
      </For>
      <span class={styles.close}>
        <DialogClose
          render={(close) => (
            <IconButton {...close} icon="close" label="닫기" keys="Esc" variant="glass" />
          )}
        />
      </span>
    </>
  );
}

function Status(props: { status: CategoryStatus | undefined }) {
  return (
    <Show
      when={props.status}
      fallback={
        <span class={[styles.status, skeleton.place]}>
          <Bar width="72px" />
        </span>
      }
    >
      {(status) => (
        <span class={styles.status} data-tone={status().warns ? "warning" : undefined}>
          <Show when={status().warns}>
            <Icon name="warning" size={12} />
          </Show>
          <span>{status().text}</span>
        </span>
      )}
    </Show>
  );
}
