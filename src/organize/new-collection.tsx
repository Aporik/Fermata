import { toast } from "@ui-sdk/solid/toast";
import { createSignal, For, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { Button, IconButton } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverCheck, PopoverNew, PopoverSeparator } from "../ui/components/popover";
import type { Organizer } from "./organizer";
import styles from "./organize.module.css";

async function createWith(organizer: Organizer, name: string, items: ItemId[]) {
  const created = await organizer.create(name, items);
  if (created) toast.success("재생목록에 저장했어요.", { description: created.name });
}

/** Names an empty list, then opens it. */
export function NewCollectionButton(props: { organizer: Organizer }) {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="새 재생목록"
      align="end"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} variant="primary" size="sm" icon="add">
          새 재생목록
        </Button>
      )}
    >
      <NameForm
        focused
        label="재생목록 이름"
        placeholder="재생목록 이름"
        submitLabel="만들기"
        onSubmit={(name) => {
          setOpen(false);
          void props.organizer.create(name, []).then((created) => {
            if (created) location.hash = `collection/${created.id}`;
          });
        }}
      />
    </Popover>
  );
}

/** Place one near the app's root, for menus that close before the name is typed. */
export function NewCollectionDialog(props: { organizer: Organizer }) {
  return (
    <Dialog
      title="새 재생목록"
      open={props.organizer.naming() !== undefined}
      onOpenChange={(open) => !open && props.organizer.endNaming()}
    >
      <Show when={props.organizer.naming()}>
        {(items) => (
          <div class={styles.form}>
            <NameForm
              focused
              label="재생목록 이름"
              placeholder="재생목록 이름"
              submitLabel="만들기"
              onSubmit={(name) => {
                props.organizer.endNaming();
                void createWith(props.organizer, name, items());
              }}
            />
          </div>
        )}
      </Show>
    </Dialog>
  );
}

/** Saves one item to the person's lists from a button. A box is checked while the item is inside. */
export function SaveToCollection(props: { organizer: Organizer; item: ItemId }) {
  return (
    <Popover
      title="재생목록에 저장"
      align="end"
      trigger={(trigger) => (
        <IconButton {...trigger} icon="playlistAdd" label="재생목록에 저장" shape="tool" />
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
        label="새 재생목록"
        placeholder="재생목록 이름"
        submitLabel="만들기"
        onSubmit={(name) => void props.organizer.create(name, [props.item])}
      />
    </Popover>
  );
}
