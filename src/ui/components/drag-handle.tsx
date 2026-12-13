import { createSignal, flush } from "solid-js";
import styles from "./drag-handle.module.css";
import { Icon } from "./icon";

/** Moves the `li` around it among its siblings, by dragging or with the arrow keys. */
export function DragHandle(props: { label: string; onMove: (from: number, to: number) => void }) {
  const [dragging, setDragging] = createSignal(false);
  let handle: HTMLButtonElement | undefined;

  const rows = () => [...(handle?.closest("li")?.parentElement?.children ?? [])];
  const place = () => rows().findIndex((row) => row.contains(handle!));

  function move(to: number) {
    const from = place();
    if (to === from || to < 0 || to >= rows().length) return;
    props.onMove(from, to);
    flush();
    // A row that moves in the page loses the focus.
    handle?.focus();
  }

  function drag(event: PointerEvent) {
    const over = document.elementFromPoint(event.clientX, event.clientY);
    move(rows().findIndex((row) => row.contains(over)));
  }

  function stop() {
    setDragging(false);
    removeEventListener("pointermove", drag);
    removeEventListener("pointerup", stop);
    removeEventListener("pointercancel", stop);
  }

  return (
    <button
      ref={(element) => (handle = element)}
      type="button"
      class={styles.handle}
      data-dragging={dragging() ? "" : undefined}
      aria-label={`${props.label} 옮기기`}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        setDragging(true);
        addEventListener("pointermove", drag);
        addEventListener("pointerup", stop);
        addEventListener("pointercancel", stop);
      }}
      onKeyDown={(event) => {
        const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
        if (!step) return;
        event.preventDefault();
        move(place() + step);
      }}
    >
      <Icon name="drag" />
    </button>
  );
}
