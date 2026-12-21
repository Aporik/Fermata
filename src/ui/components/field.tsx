import { Field as FieldRoot, FieldDescription, FieldError, FieldLabel } from "@ui-sdk/solid/field";
import { Input, InputClear, InputGroup } from "@ui-sdk/solid/input";
import { omit, Show, type ComponentProps } from "solid-js";
import styles from "./field.module.css";
import { Icon, type IconName } from "./icon";
import { Kbd } from "./kbd";

export function Field(
  props: Omit<ComponentProps<typeof Input>, "class" | "style"> & {
    label: string;
    description?: string;
    error?: string;
    /** Puts the label in front of the input instead of above it. */
    inline?: boolean;
  },
) {
  const input = omit(props, "label", "description", "error", "inline");
  return (
    <FieldRoot
      class={styles.field}
      data-inline={props.inline ? "" : undefined}
      invalid={props.error ? true : undefined}
      disabled={!!props.disabled}
    >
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
  /** Shows what belongs in the field. Defaults to the label. */
  placeholder?: string;
  icon?: IconName;
  keys?: string;
  ref?: (input: HTMLInputElement) => void;
  onInput: (value: string) => void;
  onSubmit?: () => void;
  /** Runs instead of emptying the field. */
  onEscape?: () => void;
}) {
  return (
    <InputGroup class={styles.search} role={props.icon ? undefined : "search"}>
      <Icon name={props.icon ?? "search"} />
      <Input
        ref={props.ref}
        type="text"
        aria-label={props.label}
        placeholder={props.placeholder ?? props.label}
        value={props.value}
        onValueChange={(value) => props.onInput(value)}
        onKeyDown={(event: KeyboardEvent) => {
          // An input method also ends its composition with Enter.
          if (event.isComposing) return;
          if (event.key === "Enter") props.onSubmit?.();
          if (event.key === "Escape" && props.onEscape) {
            event.preventDefault();
            props.onEscape();
          }
        }}
      />
      <InputClear class={styles.clear} aria-label={`${props.label} 지우기`}>
        <Icon name="close" />
      </InputClear>
      <Show when={!props.value && props.keys}>{(keys) => <Kbd>{keys()}</Kbd>}</Show>
    </InputGroup>
  );
}
