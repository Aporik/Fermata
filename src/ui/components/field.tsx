import { Field as FieldRoot, FieldDescription, FieldError, FieldLabel } from "@ui-sdk/solid/field";
import { Input, InputClear, InputGroup } from "@ui-sdk/solid/input";
import { omit, Show, type ComponentProps } from "solid-js";
import styles from "./field.module.css";
import { Icon } from "./icon";
import { Kbd } from "./kbd";

export function Field(
  props: Omit<ComponentProps<typeof Input>, "class" | "style"> & {
    label: string;
    description?: string;
    error?: string;
  },
) {
  const input = omit(props, "label", "description", "error");
  return (
    <FieldRoot class={styles.field} invalid={props.error ? true : undefined}>
      <FieldLabel class={styles.label}>{props.label}</FieldLabel>
      <Input {...input} class={styles.input} />
      <Show when={props.description}>
        <FieldDescription class={styles.note}>{props.description}</FieldDescription>
      </Show>
      <FieldError match class={styles.note} data-tone="danger">
        {props.error}
      </FieldError>
    </FieldRoot>
  );
}

export function SearchField(props: {
  label: string;
  value: string;
  keys?: string;
  ref?: (input: HTMLInputElement) => void;
  onInput: (value: string) => void;
}) {
  return (
    <InputGroup class={styles.search} role="search">
      <Icon name="search" />
      <Input
        ref={props.ref}
        type="text"
        aria-label={props.label}
        placeholder={props.label}
        value={props.value}
        onValueChange={(value) => props.onInput(value)}
      />
      <InputClear class={styles.clear} aria-label="검색어 지우기">
        <Icon name="close" />
      </InputClear>
      <Show when={!props.value && props.keys}>{(keys) => <Kbd>{keys()}</Kbd>}</Show>
    </InputGroup>
  );
}
