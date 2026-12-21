import { For } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Menu, MenuCheckbox, MenuGroup } from "../ui/components/menu";
import { tagLabel } from "./tags";

/** Narrows a list to one of `tags`. */
export function TagMenu(props: {
  tags: string[];
  tag: string | undefined;
  onChange: (tag: string | undefined) => void;
  /** The bar over a list floats its buttons. */
  floating?: boolean;
}) {
  return (
    <Menu
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          icon="tag"
          label="태그"
          variant={props.floating ? "float" : "secondary"}
          size={props.floating ? "lg" : undefined}
          active={props.tag !== undefined}
        />
      )}
    >
      <MenuGroup
        label="태그"
        onReset={props.tag === undefined ? undefined : () => props.onChange(undefined)}
      >
        <For each={props.tags}>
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
