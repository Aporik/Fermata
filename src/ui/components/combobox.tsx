import {
  Combobox as ComboboxRoot,
  ComboboxContent,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@ui-sdk/solid/combobox";
import { For, Show } from "solid-js";
import styles from "./combobox.module.css";
import field from "./field.module.css";
import { Icon, type IconName } from "./icon";
import menu from "./menu.module.css";
import { Thumbnail } from "./thumbnail";

const create = "+create";

/**
 * Finds an option by the start of its label and hands it over, instead of keeping it as a value.
 * The last option makes a new one out of the text. `query` only follows typing, so the owner
 * clears it.
 */
export function Combobox(props: {
  label: string;
  placeholder?: string;
  query: string;
  onQueryChange: (query: string) => void;
  options: { value: string; label: string; description?: string; image?: string }[];
  optionIcon: IconName;
  /** Each option shows its image, or the icon in its place. */
  images?: boolean;
  onSelect: (value: string) => void;
  createLabel: string;
  onCreate: () => void;
  /** The options already match the query, as found elsewhere, so none is filtered out. */
  matched?: boolean;
  /** Leaves the look of the input to its container. */
  bare?: boolean;
  side?: "top" | "bottom";
  anchor?: Element;
}) {
  return (
    <ComboboxRoot<string>
      value={null}
      query={props.query}
      onQueryChange={(query, details) => {
        if (details.reason === "input-change") props.onQueryChange(query);
        else details.cancel();
      }}
      onValueChange={(value, details) => {
        details.cancel();
        if (value === create) props.onCreate();
        else if (value) props.onSelect(value);
      }}
      filter={(item, query) =>
        item.value === create || props.matched || normalize(item.label).startsWith(normalize(query))
      }
      autoHighlight
    >
      <ComboboxInput
        class={props.bare ? styles.bare : field.input}
        aria-label={props.label}
        placeholder={props.placeholder ?? props.label}
      />
      <ComboboxContent
        class={menu.menu}
        side={props.side ?? "bottom"}
        align="start"
        anchor={props.anchor}
        sideOffset={6}
      >
        <ComboboxList class={menu.list}>
          <For each={props.options}>
            {(option) => (
              <ComboboxItem class={styles.item} value={option.value} label={option.label}>
                <Show when={props.images} fallback={<Icon name={props.optionIcon} />}>
                  <span class={styles.image}>
                    <Thumbnail shape="compact" image={option.image} icon={props.optionIcon} />
                  </span>
                </Show>
                <span class={styles.text}>
                  <span>{option.label}</span>
                  <span class={styles.description}>{option.description}</span>
                </span>
                <EnterHint />
              </ComboboxItem>
            )}
          </For>
          {/* The library hides its own separator while the options are filtered. */}
          <div class={styles.separator} />
          <ComboboxItem class={styles.item} value={create} label={props.createLabel}>
            <Icon name="add" />
            <span class={styles.text}>{props.createLabel}</span>
            <EnterHint />
          </ComboboxItem>
        </ComboboxList>
      </ComboboxContent>
    </ComboboxRoot>
  );
}

function EnterHint() {
  return (
    <span class={styles.enter}>
      <Icon name="enter" size={14} />
    </span>
  );
}

function normalize(text: string) {
  return text.normalize("NFKC").toLowerCase().trim();
}
