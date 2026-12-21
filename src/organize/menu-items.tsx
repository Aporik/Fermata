import { For, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { MenuCheckbox, MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { useOrganizer, type Organizer } from "./organizer";

/**
 * Saves an item to the person's lists. Goes first in an item's menu, with a line after it unless
 * it is `alone`, since it gets the item somewhere.
 */
export function OrganizeMenuItems(props: { item: ItemId; alone?: boolean }) {
  const organizer = useOrganizer();
  return (
    <Show when={organizer}>
      {(organizer) => (
        <>
          <SaveToCollectionSub organizer={organizer()} items={[props.item]} />
          <Show when={!props.alone}>
            <MenuSeparator />
          </Show>
        </>
      )}
    </Show>
  );
}

/** A list is checked while it holds every one of `items`. */
export function SaveToCollectionSub(props: { organizer: Organizer; items: ItemId[] }) {
  return (
    <MenuSub icon="playlistAdd" label="재생목록에 저장" disabled={props.items.length === 0}>
      <For each={props.organizer.collections()}>
        {(collection) => (
          <MenuCheckbox
            label={collection.name}
            value={`${collection.items.length}개`}
            checked={props.items.every((item) => collection.items.includes(item))}
            onChange={(checked) => props.organizer.put(collection.id, props.items, checked)}
          />
        )}
      </For>
      <Show when={props.organizer.collections().length > 0}>
        <MenuSeparator />
      </Show>
      <MenuItem icon="add" onSelect={() => props.organizer.askForName(props.items)}>
        새 재생목록
      </MenuItem>
    </MenuSub>
  );
}
