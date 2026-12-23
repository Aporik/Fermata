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
  createEffect(
    () => props.open,
    () => aim(),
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
        onKeyDown={(event: KeyboardEvent & { currentTarget: HTMLElement }) => {
          // Fullscreen shows only the picture, not what deletes it.
          if (!props.open || document.fullscreenElement) return;
          if (!pressesDelete(event, event.currentTarget)) return;
          event.preventDefault();
          props.onDelete();
        }}
        // Fullscreen takes the focus from the viewer and does not give it back.
        onFullscreenChange={(event: Event & { currentTarget: HTMLElement }) => {
          if (!document.fullscreenElement && document.activeElement === document.body)
            event.currentTarget.focus({ preventScroll: true });
        }}
      >
        <div class={styles.content}>{props.children}</div>
      </DialogContent>
    </Dialog>
  );
}
