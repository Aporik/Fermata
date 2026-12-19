import { createSignal, For, Show } from "solid-js";
import { Button } from "../ui/components/button";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverCheck, PopoverSeparator } from "../ui/components/popover";
import { fold } from "./fold";

/** The tag the setlist keeps, which the person's own tags never hold. */
const SINGING = "singing";

/** The `singing` tag as the setlist holds it, which the title suggests until the person sets it. */
export interface Singing {
  on: boolean;
  set: (on: boolean) => void;
}

/** Shows an item's tags and edits them. Each change is saved at once. */
export function TagsButton(props: {
  tags: string[];
  /** Absent until the setlist is read. */
  singing?: Singing;
  /** Tags on other items, offered while the popover opens. */
  known: () => Promise<string[]>;
  onChange: (tags: string[]) => void;
}) {
  const [known, setKnown] = createSignal<string[]>([]);
  const has = (tag: string) => props.tags.some((other) => fold(other) === fold(tag));
  const all = () => [...props.tags, ...known().filter((tag) => !has(tag))];
  const shown = () => [...(props.singing?.on ? [SINGING] : []), ...props.tags];
  const put = (tag: string, on: boolean) =>
    props.onChange(
      on
        ? has(tag)
          ? props.tags
          : [...props.tags, tag]
        : props.tags.filter((other) => fold(other) !== fold(tag)),
    );
  /** A typed `singing` sets the setlist's tag, and does nothing until the setlist is read. */
  const add = (tag: string) => (fold(tag) === SINGING ? props.singing?.set(true) : put(tag, true));

  return (
    <Popover
      title="태그"
      onOpenChange={(open) => {
        if (open) void props.known().then(setKnown, () => setKnown([]));
      }}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="tag">
          {shown().join(", ") || "태그 추가"}
        </Button>
      )}
    >
      <Show when={props.singing}>
        {(singing) => (
          <PopoverCheck
            label={SINGING}
            checked={singing().on}
            onChange={(on) => singing().set(on)}
          />
        )}
      </Show>
      <For each={all()}>
        {(tag) => <PopoverCheck label={tag} checked={has(tag)} onChange={(on) => put(tag, on)} />}
      </For>
      <Show when={all().length > 0 || props.singing}>
        <PopoverSeparator />
      </Show>
      <NameForm label="새 태그" placeholder="새 태그" submitLabel="추가" onSubmit={add} />
    </Popover>
  );
}
