import { For, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { MenuCheckbox, MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { holdsAll, type Organizer } from "./organizer";

export function CollectionMenuItems(props: { onRename: () => void; onDelete: () => void }) {
  return (
    <>
      <MenuItem icon="edit" onSelect={() => props.onRename()}>
        이름 바꾸기
      </MenuItem>
      <MenuSeparator />
      <MenuItem icon="trash" danger onSelect={() => props.onDelete()}>
        재생목록 삭제
      </MenuItem>
    </>
  );
}

/** A list is checked while it holds every one of `items`. Without any list it asks for a new one. */
export function SaveToCollectionSub(props: { organizer: Organizer; items: ItemId[] }) {
  const create = () => props.organizer.askForName(props.items);
  return (
    <Show
      when={props.organizer.collections().length > 0}
      fallback={
        <MenuItem icon="playlistAdd" disabled={props.items.length === 0} onSelect={create}>
          새 재생목록에 저장
        </MenuItem>
      }
    >
      <MenuSub icon="playlistAdd" label="재생목록에 저장" disabled={props.items.length === 0}>
        <For each={props.organizer.collections()}>
          {(collection) => (
            <MenuCheckbox
              label={collection.name}
              value={`${collection.items.length}개`}
              checked={holdsAll(collection, props.items)}
              onChange={(checked) => props.organizer.put(collection.id, props.items, checked)}
            />
          )}
        </For>
        <MenuSeparator />
        <MenuItem icon="add" onSelect={create}>
          새 재생목록
        </MenuItem>
      </MenuSub>
    </Show>
  );
}
