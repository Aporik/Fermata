import { toast } from "@ui-sdk/solid/toast";
import { For, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { IconButton } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverCheck, PopoverNew, PopoverSeparator } from "../ui/components/popover";
import type { Organizer } from "./organizer";
import styles from "./organize.module.css";

/** Names a new collection. An empty one opens, and one that holds items stays where it was. */
async function create(organizer: Organizer, name: string, items: ItemId[]) {
  const created = await organizer.create(name, items);
  if (!created) return;
  if (items.length === 0) location.hash = `collection/${created.id}`;
  else toast.success("컬렉션에 저장했어요.", { description: created.name });
}

/** Place one near the app's root, for menus that close before the name is typed. */
export function NewCollectionDialog(props: { organizer: Organizer }) {
  return (
    <Dialog
      title="새 컬렉션"
      open={props.organizer.naming() !== undefined}
      onOpenChange={(open) => !open && props.organizer.endNaming()}
    >
      <Show when={props.organizer.naming()}>
        {(items) => (
          <div class={styles.form}>
            <NameForm
              focused
              label="컬렉션 이름"
              placeholder="컬렉션 이름"
              submitLabel="만들기"
              onSubmit={(name) => {
                props.organizer.endNaming();
                void create(props.organizer, name, items());
              }}
            />
          </div>
        )}
      </Show>
    </Dialog>
  );
}

/** Saves one item to collections from a button. A box is checked while the item is inside. */
export function SaveToCollection(props: { organizer: Organizer; item: ItemId }) {
  return (
    <Popover
      title="컬렉션에 저장"
      align="end"
      trigger={(trigger) => (
        <IconButton {...trigger} icon="collection" label="컬렉션에 저장" shape="tool" />
      )}
    >
      <For each={props.organizer.collections()}>
        {(collection) => (
          <PopoverCheck
            label={collection.name}
            value={`${collection.items.length}개`}
            checked={collection.items.includes(props.item)}
            onChange={(checked) => props.organizer.put(collection.id, [props.item], checked)}
          />
        )}
      </For>
      <Show when={props.organizer.collections().length > 0}>
        <PopoverSeparator />
      </Show>
      <PopoverNew
        label="새 컬렉션"
        placeholder="컬렉션 이름"
        submitLabel="만들기"
        onSubmit={(name) => void create(props.organizer, name, [props.item])}
      />
    </Popover>
  );
}
