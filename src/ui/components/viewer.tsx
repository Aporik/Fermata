import type { JSX } from "@solidjs/web";
import { Dialog, DialogBackdrop, DialogContent } from "@ui-sdk/solid/dialog";
import { createEffect, untrack } from "solid-js";
import { pressesDelete } from "./delete-key";
import dialog from "./dialog.module.css";
import styles from "./viewer.module.css";

/** Shows one thing of a list large, over the list. It has to hold a `DialogClose`. */
export function Viewer(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  label: string;
  /** Leaves room for a 16:9 picture as wide as the viewer, which `--viewer-width` is. */
  media?: boolean;
  /** The `[data-card]` that gets the focus back. The viewer grows from its `li` and returns there. */
  origin: () => HTMLElement | undefined;
  /** What Delete does while the viewer is open. */
  onDelete: () => void;
  children: JSX.Element;
}) {
  let content: HTMLElement | undefined;
  /** Tells the CSS how far each edge of the viewer is from the same edge of the card. */
  function aim() {
    const card = untrack(() => props.origin())
      ?.closest("li")
      ?.getBoundingClientRect();
    const viewer = content?.getBoundingClientRect();
    if (!content || !viewer?.width) return;
    const near = card && card.bottom > 0 && card.top < innerHeight;
    if (!near || matchMedia("(prefers-reduced-motion: reduce)").matches) {
      content.style.removeProperty("--from");
      return;
    }
    const edges = [
      card.top - viewer.top,
      viewer.right - card.right,
      viewer.bottom - card.bottom,
      card.left - viewer.left,
    ];
    content.style.setProperty("--from", edges.map((edge) => `${edge}px`).join(" "));
  }
  function press(event: KeyboardEvent) {
    // Fullscreen shows only the picture, not what deletes it.
    if (!content || document.fullscreenElement || !pressesDelete(event, content)) return;
    event.preventDefault();
    props.onDelete();
  }
  createEffect(
    () => props.open,
    (open) => {
      aim();
      if (!open) return;
      // On the window, since the player gives up the focus after a press on its sliders.
      addEventListener("keydown", press);
      return () => removeEventListener("keydown", press);
    },
  );
  return (
    <Dialog open={props.open} onOpenChange={(open) => props.onOpenChange(open)}>
      <DialogBackdrop class={dialog.backdrop} />
      <DialogContent
        ref={(element: HTMLElement) => (content = element)}
        class={styles.viewer}
        data-media={props.media ? "" : undefined}
        aria-label={props.label}
        initialFocus="content"
        finalFocus={() => props.origin()}
      >
        <div class={styles.content}>{props.children}</div>
      </DialogContent>
    </Dialog>
  );
}
