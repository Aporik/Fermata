import { createSignal } from "solid-js";

const KEY = "fermata.autoplay";

function kept(): boolean {
  try {
    return localStorage.getItem(KEY) !== "off";
  } catch {
    // On, as on the first launch.
    return true;
  }
}

const [autoplay, set] = createSignal(kept());

/** Whether Watch goes through a channel's or a search's list. Playlists always play through. */
export { autoplay };

export function setAutoplay(on: boolean) {
  set(on);
  try {
    localStorage.setItem(KEY, on ? "on" : "off");
  } catch {
    // Holds until Fermata quits.
  }
}
