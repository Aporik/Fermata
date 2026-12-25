import { render } from "@solidjs/web";
import type { JSX } from "@solidjs/web";
import { scrollOverLinks } from "./autoscroll";
import { markKeyboardFocus } from "./focus-mark";
import { smoothWheel } from "./smooth-wheel";
import { applyTheme } from "./theme";
import "./global.css";

export function mount(app: () => JSX.Element) {
  applyTheme();
  scrollOverLinks();
  smoothWheel();
  markKeyboardFocus();
  render(app, document.getElementById("root")!);
}
