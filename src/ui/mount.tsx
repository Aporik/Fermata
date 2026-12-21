import { render } from "@solidjs/web";
import type { JSX } from "@solidjs/web";
import { scrollOverLinks } from "./autoscroll";
import { smoothWheel } from "./smooth-wheel";
import "./global.css";

export function mount(app: () => JSX.Element) {
  scrollOverLinks();
  smoothWheel();
  render(app, document.getElementById("root")!);
}
