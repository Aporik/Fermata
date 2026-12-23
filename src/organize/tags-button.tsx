import { createSignal, For, Show } from "solid-js";
import { Button } from "../ui/components/button";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverCheck, PopoverSeparator } from "../ui/components/popover";
import { Tooltip } from "../ui/components/tooltip";
import { fold } from "./fold";
import { distinct, SINGING, tagLabel, tagNamed } from "./tags";
import styles from "./organize.module.css";

/** The `singing` tag as the setlist holds it, which the title suggests until the person sets it. */
export interface Singing {
  on: boolean;
  set: (on: boolean) => void;
}

/** A name longer than this is no tag. */
const LONGEST = 40;

/** Shows an item's tags and edits them. Each change is saved at once. */
export function TagsButton(props: {
  /** Built-in tags, then the person's own, without `singing`. */
  tags: string[];
  /** The built-in tags for what the item is. */
  offered: string[];
  /** Absent until the setlist is read. */
  singing?: Singing;
  /** Tags of the person's own on other items, offered while the popover opens. */
  known: () => Promise<string[]>;
  onChange: (tag: string, on: boolean) => void;
}) {
  const [known, setKnown] = createSignal<string[]>([]);
  /** Every tag that was on while the popover is open, so one taken off can be put back. */
  const [seen, setSeen] = createSignal<string[]>([]);
  const shown = () => [...(props.singing?.on ? [SINGING] : []), ...props.tags];
  const has = (tag: string) => shown().some((other) => fold(other) === fold(tag));
  const all = () =>
    distinct([...props.offered, ...known(), ...seen(), ...shown()]).filter(
      (tag) => tag !== SINGING || props.singing,
    );
  const names = () => shown().map(tagLabel).join(", ");
  function put(tag: string, on: boolean) {
    setSeen((before) => [...before, ...shown()]);
    if (tag === SINGING) props.singing?.set(on);
    else props.onChange(tag, on);
  }

  return (
    <Popover
      title="태그 편집"
      onOpenChange={(open) => {
        setSeen([]);
        if (open) void props.known().then(setKnown, () => setKnown([]));
      }}
      trigger={(trigger) => (
        <Tooltip
          {...trigger}
          label={names()}
          disabled={!names()}
          render={(trigger) => (
            <Button
              {...trigger}
              variant="ghost"
              size="sm"
              icon="tag"
              aria-label={names() ? `태그 편집: ${names()}` : "태그 편집"}
            >
              <span class={styles.tagNames}>{names() || "태그"}</span>
            </Button>
          )}
        />
      )}
    >
      <div class={styles.tagList}>
        <For each={all()}>
          {(tag) => (
            <PopoverCheck
              label={tagLabel(tag)}
              checked={has(tag)}
              onChange={(on) => put(tag, on)}
            />
          )}
        </For>
      </div>
      <Show when={all().length > 0}>
        <PopoverSeparator />
      </Show>
      <NameForm
        label="새 태그"
        placeholder="새 태그"
        submitLabel="태그 만들기"
        maxLength={LONGEST}
        onSubmit={(name) => put(tagNamed(name), true)}
      />
    </Popover>
  );
}
