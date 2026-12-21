import { createSignal } from "solid-js";

function kept(key: string): boolean {
  try {
    return localStorage.getItem(key) !== "off";
  } catch {
    // On, as on the first launch.
    return true;
  }
}

/** A choice kept in the WebView, on until the person turns it off. */
export function keptSwitch(key: string): [on: () => boolean, set: (on: boolean) => void] {
  const [on, setOn] = createSignal(kept(key));
  return [
    on,
    (next) => {
      setOn(next);
      try {
        localStorage.setItem(key, next ? "on" : "off");
      } catch {
        // Holds until Fermata quits.
      }
    },
  ];
}
