import { createContext, createSignal, onFlush } from "solid-js";
import type { ApiConnection } from "../desktop/bindings";
import { POPUP } from "../ui/components/popups";
import type { Models } from "./models";

export const categoryIds = [
  "general",
  "account",
  "analysis",
  "translation",
  "engine",
  "trash",
] as const;
export type CategoryId = (typeof categoryIds)[number];

/** The controls that other screens lead to, by element ID, with the category that holds each. */
const controls = {
  "setting-automation": "general",
  "setting-sign-in": "account",
  "setting-summary-model": "analysis",
  "setting-translation-model": "translation",
  "setting-tool": "engine",
} satisfies Record<string, CategoryId>;
export type ControlId = keyof typeof controls;

/** Where Settings opens. */
export interface SettingsTarget {
  category: CategoryId;
  /** Takes the focus as soon as its category shows it. */
  control?: ControlId;
  /** Stands in place of the category until the person goes back. */
  api?: ApiConnecting;
}

/** Entering or changing the API connection. */
export interface ApiConnecting {
  /** What the connection is for. */
  models: Models;
  saved: ApiConnection | null;
  /** Asks whether to delete the connection, over what is typed. */
  forgetting: boolean;
  /** Runs once the category is back. `changed` tells that the connection is saved or deleted. */
  onLeave: (changed: boolean) => void;
}

export const toControl = (control: ControlId): SettingsTarget => ({
  category: controls[control],
  control,
});

interface Opening {
  /** Without motion, as for a keyboard shortcut. */
  still?: boolean;
}

export type Settings = ReturnType<typeof createSettings>;

/** Which category Settings shows, and whether it is open. The last one opens again until quit. */
export function createSettings() {
  const [target, setTarget] = createSignal<SettingsTarget>({ category: "general" });
  const [opened, setOpened] = createSignal(false);
  const [still, setStill] = createSignal(false);
  /** What had the focus. A menu or popover gives it back to its own trigger. */
  let opener: Element | null = null;
  function leaveApi(changed: boolean) {
    const { category, api } = target();
    if (!api) return;
    setTarget({ category });
    onFlush(() => api.onLeave(changed));
  }
  return {
    target,
    opened,
    still,
    /** Opens on `next`, or on the category looked at last. */
    open(next?: SettingsTarget, how?: Opening) {
      const active = document.activeElement;
      if (!opened()) opener = active?.closest(POPUP) ? null : active;
      function show() {
        setTarget((last) => next ?? { category: last.category });
        setStill(how?.still ?? false);
        setOpened(true);
      }
      // What lies outside the fullscreen element takes no input.
      if (document.fullscreenElement) void document.exitFullscreen().finally(show);
      else show();
    },
    close(how?: Opening) {
      setStill(how?.still ?? false);
      setOpened(false);
    },
    show: (category: CategoryId) => setTarget({ category }),
    connectApi: (api: Omit<ApiConnecting, "forgetting">) =>
      setTarget(({ category }) => ({ category, api: { ...api, forgetting: false } })),
    askToForgetApi: () =>
      setTarget((last) => ({ ...last, api: last.api && { ...last.api, forgetting: true } })),
    leaveApi,
    /** Goes back one step, to the form or to the category. Returns whether there was one. */
    back() {
      const { category, api } = target();
      if (!api) return false;
      if (api.forgetting) setTarget({ category, api: { ...api, forgetting: false } });
      else leaveApi(false);
      return true;
    },
    /** What led to Settings is gone, as a notice goes once its problem is solved. */
    orphaned: () => opener !== null && !opener.isConnected,
  };
}

/** The app's one Settings, for anything that leads to it. */
export const SettingsContext = createContext<Settings>();
