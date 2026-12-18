import { For, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { Icon } from "../ui/components/icon";
import { MenuCheckbox, MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { useOrganizer } from "./organizer";
import styles from "./organize.module.css";

/**
 * Marks an item a favorite and saves it to collections. Goes first in an item's menu, with a line
 * after it unless it is `alone`, since it gets the item somewhere.
 */
export function OrganizeMenuItems(props: { item: ItemId; alone?: boolean }) {
  const organizer = useOrganizer();
  return (
    <Show when={organizer}>
      {(organizer) => (
        <>
          <MenuItem
            icon={organizer().isFavorite(props.item) ? "favorited" : "favorite"}
            onSelect={() =>
              organizer().isFavorite(props.item)
                ? organizer().unfavorite(props.item)
                : organizer().setFavorite(props.item, true)
            }
          >
            {organizer().isFavorite(props.item) ? "즐겨찾기에서 빼기" : "즐겨찾기에 추가"}
          </MenuItem>
          <MenuSub icon="collection" label="컬렉션에 저장">
            <For each={organizer().collections()}>
              {(collection) => (
                <MenuCheckbox
                  label={collection.name}
                  value={`${collection.items.length}개`}
                  checked={collection.items.includes(props.item)}
                  onChange={(checked) => organizer().put(collection.id, [props.item], checked)}
                />
              )}
            </For>
            <Show when={organizer().collections().length > 0}>
              <MenuSeparator />
            </Show>
            <MenuItem icon="add" onSelect={() => organizer().askForName([props.item])}>
              새 컬렉션
            </MenuItem>
          </MenuSub>
          <Show when={!props.alone}>
            <MenuSeparator />
          </Show>
        </>
      )}
    </Show>
  );
}

/** A star among a card's facts while the item is a favorite. */
export function FavoriteMark(props: { item: ItemId }) {
  const organizer = useOrganizer();
  return (
    <Show when={organizer?.isFavorite(props.item)}>
      <span class={styles.mark} role="img" aria-label="즐겨찾기">
        <Icon name="favorited" size={13} />
      </span>
    </Show>
  );
}
