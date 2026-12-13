import { flush } from "solid-js";

/** Moves the focus to what took the place of the button that was just pressed. */
export function focusNext(selector: string) {
  flush();
  document.querySelector<HTMLElement>(selector)?.focus();
}
