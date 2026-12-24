import type { JSX } from "@solidjs/web";
import { createMemo, For, onSettled, type ComponentProps } from "solid-js";
import { SortableList } from "../components/sortable-list";
import styles from "./row-list.module.css";
import type { RowSelection } from "./row-selection";
import type { VideoRow } from "./video-row";
import { createVirtualRows } from "./virtual-rows";

/** Pixels a row is tall, as `row-list.module.css` sets it, and between two rows. */
const ROW = 84;
const GAP = 2;

/**
 * The `VideoRow`s of a list as long as any, of which only those near the view of the `main` around
 * it are in the page. The mouse selects them with `selection`, and moves them while `onMove` is
 * there.
 */
export function RowList(props: {
  class: string;
  /** Names each row once, in their order. */
  keys: string[];
  /** Whether Tab stops at a row, as it does by default. */
  stops?: (key: string) => boolean;
  selection?: RowSelection;
  onMove?: (from: number, to: number) => void;
  children: (
    key: string,
    virtual: () => NonNullable<ComponentProps<typeof VideoRow>["virtual"]>,
  ) => JSX.Element;
}) {
  // A store changes its array in place, and a drag tells by another array that the list changed.
  const keys = createMemo(() => [...props.keys]);
  const rows = createVirtualRows({
    keys,
    height: ROW,
    gap: GAP,
    stops: (key) => props.stops?.(key) ?? true,
  });
  let list: HTMLElement | undefined;
  onSettled(() => list && props.selection?.attach(list));
  return (
    <SortableList
      ref={(element) => {
        list = element;
        rows.attach(element);
      }}
      class={`${styles.rows} ${props.class}`}
      onMove={props.onMove}
      virtual={{ keys: keys(), pitch: rows.pitch, length: rows.length() }}
    >
      <For each={rows.rows()}>
        {(key) =>
          props.children(key, () => ({
            top: rows.topOf(key),
            place: rows.placeOf(key),
            count: keys().length,
          }))
        }
      </For>
    </SortableList>
  );
}
