import { render } from "@solidjs/web";
import type { JSX } from "@solidjs/web";
import "./global.css";

export function mount(app: () => JSX.Element) {
  render(app, document.getElementById("root")!);
}
