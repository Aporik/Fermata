import { createSignal, For, Show } from "solid-js";
import { Button } from "../ui/components/button";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverCheck, PopoverSeparator } from "../ui/components/popover";
import { fold } from "./fold";

/** Shows an item's tags and edits them. Each change is saved at once. */
export function TagsButton(props: {
  tags: string[];
  /** Tags on other items, offered while the popover opens. */
  known: () => Promise<string[]>;
  onChange: (tags: string[]) => void;
}) {
  const [known, setKnown] = createSignal<string[]>([]);
  const has = (tag: string) => props.tags.some((other) => fold(other) === fold(tag));
  const all = () => [...props.tags, ...known().filter((tag) => !has(tag))];
  const put = (tag: string, on: boolean) =>
    props.onChange(
      on
        ? has(tag)
          ? props.tags
          : [...props.tags, tag]
        : props.tags.filter((other) => fold(other) !== fold(tag)),
    );

  return (
    <Popover
      title="태그"
      onOpenChange={(open) => {
        if (open) void props.known().then(setKnown, () => setKnown([]));
      }}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="tag">
          {props.tags.join(", ") || "태그 추가"}
        </Button>
      )}
    >
      <For each={all()}>
        {(tag) => <PopoverCheck label={tag} checked={has(tag)} onChange={(on) => put(tag, on)} />}
      </For>
      <Show when={all().length > 0}>
        <PopoverSeparator />
      </Show>
      <NameForm
        label="새 태그"
        placeholder="새 태그"
        submitLabel="추가"
        onSubmit={(tag) => put(tag, true)}
      />
    </Popover>
  );
}
