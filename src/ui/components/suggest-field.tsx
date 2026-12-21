import {
  Autocomplete,
  AutocompleteContent,
  AutocompleteInput,
  AutocompleteItem,
  AutocompleteList,
} from "@ui-sdk/solid/autocomplete";
import { Field as FieldRoot, FieldError, FieldLabel } from "@ui-sdk/solid/field";
import { createMemo, For } from "solid-js";
import field from "./field.module.css";
import menu from "./menu.module.css";

/** A field that takes any text and offers some. */
export function SuggestField(props: {
  label: string;
  placeholder?: string;
  value: string;
  onValueChange: (value: string) => void;
  suggestions: string[];
  error?: string;
  disabled?: boolean;
  ref?: (input: HTMLInputElement) => void;
}) {
  const matches = (text: string) => text.toLowerCase().includes(props.value.trim().toLowerCase());
  // A wrong name still shows what there is.
  const some = createMemo(() => props.suggestions.some(matches));
  return (
    <FieldRoot
      class={field.field}
      invalid={props.error ? true : undefined}
      disabled={!!props.disabled}
    >
      <FieldLabel class={field.label}>{props.label}</FieldLabel>
      <Autocomplete
        value={props.value}
        onValueChange={(value) => props.onValueChange(value)}
        filter={(item) => !some() || matches(item.label)}
        onOpenChange={(open, details) => {
          if (open && !props.suggestions.length) details.cancel();
        }}
        openOnFocus
      >
        <AutocompleteInput
          ref={props.ref}
          class={field.input}
          placeholder={props.placeholder}
          spellcheck={false}
        />
        <AutocompleteContent class={menu.menu} side="bottom" align="start" sideOffset={6}>
          <AutocompleteList class={menu.list}>
            <For each={props.suggestions}>
              {(text) => (
                <AutocompleteItem class={menu.item} value={text}>
                  {text}
                </AutocompleteItem>
              )}
            </For>
          </AutocompleteList>
        </AutocompleteContent>
      </Autocomplete>
      <FieldError match class={field.note} data-tone="danger">
        {props.error}
      </FieldError>
    </FieldRoot>
  );
}
