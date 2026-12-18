import type { ItemId } from "../../desktop/bindings";
import { MenuItem } from "../../ui/components/menu";
import { multiview } from "./multiview";

/** Puts a saved item on the multiview stage or takes it off. Goes first in the item's menu. */
export function MultiviewMenuItem(props: { item: ItemId; title: string }) {
  const inside = () => multiview.has(props.item);
  return (
    <MenuItem
      icon={inside() ? "close" : "multiviewAdd"}
      onSelect={() => multiview.toggle({ id: props.item, title: props.title })}
    >
      {inside() ? "멀티뷰에서 빼기" : "멀티뷰에 추가"}
    </MenuItem>
  );
}
