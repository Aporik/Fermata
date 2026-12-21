import { For } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Menu, MenuCheckbox, MenuGroup } from "../ui/components/menu";
import { builtInTags, tagLabel } from "./tags";

/** Narrows a list to one tag, a built-in one or one of the person's `own`. */
export function TagMenu(props: {
  own: string[];
  tag: string | undefined;
  onChange: (tag: string | undefined) => void;
}) {
  return (
    <Menu
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          icon="tag"
          label="태그"
          variant="secondary"
          active={props.tag !== undefined}
        />
      )}
    >
      <MenuGroup
        label="태그"
        onReset={props.tag === undefined ? undefined : () => props.onChange(undefined)}
      >
        <For each={[...builtInTags, ...props.own]}>
          {(tag) => (
            <MenuCheckbox
              label={tagLabel(tag)}
              checked={props.tag === tag}
              closeOnSelect
              onChange={(on) => props.onChange(on ? tag : undefined)}
            />
          )}
        </For>
      </MenuGroup>
    </Menu>
  );
}
