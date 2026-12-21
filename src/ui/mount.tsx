import { render } from "@solidjs/web";
import type { JSX } from "@solidjs/web";
import { scrollOverLinks } from "./autoscroll";
import "./global.css";

export function mount(app: () => JSX.Element) {
  scrollOverLinks();
  render(app, document.getElementById("root")!);
}
