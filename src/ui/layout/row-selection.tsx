import type { ComponentProps } from "solid-js";
import { createSignal, onSettled } from "solid-js";
import { SortableList } from "../components/sortable-list";
import { dragSelect, keysBetween } from "./drag-select";

export type RowSelection = ReturnType<typeof createRowSelection>;

/** Selection mode for a list of rows or cards, one for each of `keys` in order. */
export function createRowSelection(options: {
  keys: () => string[];
  /** Whether a row can be selected. */
  selectable?: (key: string) => boolean;
  /** Whether holding a row starts the mode. */
  holds?: () => boolean;
}) {
  const [chosen, setChosen] = createSignal<ReadonlySet<string>>();
  const { keys, holds } = options;
  const selectable = (key: string) => options.selectable?.(key) ?? true;

  function toggle(key: string) {
    const next = new Set(chosen());
    if (!next.delete(key)) next.add(key);
    setChosen(next);
  }

  return {
    /** The keys of the chosen rows, or `undefined` outside selection mode. */
    chosen,
    setChosen,
    /** What a row or a card needs of it. */
    of: (key: string) => {
      const now = chosen();
      if (!now) return undefined;
      return {
        selected: now.has(key),
        onToggle: selectable(key) ? () => toggle(key) : undefined,
      };
    },
    /** Lets the mouse select in `list`, which scrolls with the page. Returns what ends that. */
    attach(list: HTMLElement) {
      const scroller = list.closest("main");
      if (!scroller) return undefined;
      return dragSelect(list, scroller, {
        chosen,
        onChange: setChosen,
        holds,
        keyOf: (row) => keys()[[...list.children].indexOf(row)],
        between: (from, to) => keysBetween(keys(), from, to).filter(selectable),
      });
    },
  };
}

/** The rows of `selection`, which the mouse selects. They also move while `onMove` is there. */
export function SelectableList(
  props: Omit<ComponentProps<typeof SortableList>, "ref"> & { selection: RowSelection },
) {
  let list: HTMLElement | undefined;
  onSettled(() => list && props.selection.attach(list));
  return (
    <SortableList class={props.class} onMove={props.onMove} ref={(element) => (list = element)}>
      {props.children}
    </SortableList>
  );
}
