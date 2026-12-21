import { toast } from "@ui-sdk/solid/toast";
import { createSignal, For, Show } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import type { Trigger } from "../ui/components/menu";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverCheck, PopoverNew, PopoverSeparator } from "../ui/components/popover";
import { holdsAll, type Organizer } from "./organizer";
import styles from "./organize.module.css";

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
                void props.organizer.create(name, items()).then((created) => {
                  if (created)
                    toast.success("재생목록에 저장했어요.", { description: created.name });
                });
              }}
            />
          </div>
        )}
      </Show>
    </Dialog>
  );
}

/** Saves items to the person's lists from a button. A box is checked while every item is inside. */
export function SaveToCollection(props: {
  organizer: Organizer;
  items: ItemId[];
  /** The list the items are picked from, left out because unchecking it would drop them. */
  except?: string;
  trigger: Trigger;
  /** Runs as the popover closes after a change. */
  onSaved?: () => void;
}) {
  const collections = () =>
    props.organizer.collections().filter((collection) => collection.id !== props.except);
  let changed = false;
  function toggle(open: boolean) {
    if (open) changed = false;
    else if (changed) props.onSaved?.();
  }
  return (
    <Popover title="재생목록에 저장" align="end" onOpenChange={toggle} trigger={props.trigger}>
      <For each={collections()}>
        {(collection) => (
          <PopoverCheck
            label={collection.name}
            value={`${collection.items.length}개`}
            checked={holdsAll(collection, props.items)}
            onChange={(checked) => {
              changed = true;
              props.organizer.put(collection.id, props.items, checked);
            }}
          />
        )}
      </For>
      <Show when={collections().length > 0}>
        <PopoverSeparator />
      </Show>
      <PopoverNew
        label="새 재생목록"
        placeholder="재생목록 이름"
        submitLabel="만들기"
        onSubmit={(name) => {
          changed = true;
          void props.organizer.create(name, props.items);
        }}
      />
    </Popover>
  );
}
