import { createEffect, createMemo, createRoot, createSignal, flush } from "solid-js";

const themes = ["system", "light", "dark"] as const;
export type Theme = (typeof themes)[number];

const KEY = "fermata.theme";

function kept(): Theme {
  try {
    const value = localStorage.getItem(KEY);
    return themes.find((theme) => theme === value) ?? "system";
  } catch {
    return "system";
  }
}

const [theme, setShown] = createSignal<Theme>(kept());
export { theme };

/** Shows `next` without keeping it, as the preview's `?theme=` does. */
export function tryTheme(next: Theme) {
  setShown(next);
}

export function setTheme(next: Theme) {
  setShown(next);
  try {
    localStorage.setItem(KEY, next);
  } catch {
    // Holds until Fermata quits.
  }
}

const windowsDark = matchMedia("(prefers-color-scheme: dark)");
const [systemDark, setSystemDark] = createSignal(windowsDark.matches);
windowsDark.addEventListener("change", (event) => setSystemDark(event.matches));

/**
 * The theme on the screen, with `system` as what Windows uses now. A memo, so a choice that shows
 * the same theme reloads nothing, such as a chat frame.
 */
export const shownTheme: () => "light" | "dark" = createRoot(() =>
  createMemo(() => {
    const chosen = theme();
    if (chosen !== "system") return chosen;
    return systemDark() ? "dark" : "light";
  }),
);

/** Keeps `data-theme` on the root, which `tokens.css` reads. The first one is there on return. */
export function applyTheme() {
  createRoot(() => {
    createEffect(shownTheme, (shown) => {
      document.documentElement.dataset.theme = shown;
    });
  });
  flush();
}
