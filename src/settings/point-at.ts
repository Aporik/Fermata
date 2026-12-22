import { motion } from "../ui/motion";
import type { ControlId } from "./target";

const FADE_MS = 1200;

/**
 * Focuses a control and lights its row up, once the control is there. Its category can still be
 * loading, and the person who moves on meanwhile is left alone. Returns what ends the wait.
 */
export function pointAt(id: ControlId) {
  function reach() {
    const control = document.getElementById(id);
    if (!control || control.matches(":disabled")) return false;
    control.focus();
    const fade = motion(FADE_MS, "ease-out");
    const row = control.closest("[data-setting-row]") ?? control;
    if (fade) row.animate({ backgroundColor: ["var(--active)", "transparent"] }, fade);
    return true;
  }
  if (reach()) return undefined;
  const watch = new MutationObserver(() => {
    if (reach()) stop();
  });
  function stop() {
    watch.disconnect();
    window.removeEventListener("keydown", stop, true);
    window.removeEventListener("pointerdown", stop, true);
  }
  watch.observe(document.body, { childList: true, subtree: true, attributeFilter: ["disabled"] });
  window.addEventListener("keydown", stop, true);
  window.addEventListener("pointerdown", stop, true);
  return stop;
}
