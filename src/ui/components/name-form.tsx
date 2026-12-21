import { Input } from "@ui-sdk/solid/input";
import { createSignal, onSettled } from "solid-js";
import { Button } from "./button";
import field from "./field.module.css";
import styles from "./name-form.module.css";

/** Names a new thing on one line, inside a popover. */
export function NameForm(props: {
  label: string;
  placeholder: string;
  submitLabel: string;
  maxLength?: number;
  /** Takes the focus when it appears. Leave it out where the form is not the first thing to do. */
  focused?: boolean;
  onSubmit: (name: string) => void;
}) {
  const [name, setName] = createSignal("");
  let input: HTMLInputElement | undefined;
  onSettled(() => {
    if (props.focused) input?.focus();
  });

  return (
    <form
      class={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        const trimmed = name().trim();
        if (!trimmed) return;
        setName("");
        props.onSubmit(trimmed);
      }}
    >
      <Input
        ref={(element: HTMLInputElement) => (input = element)}
        class={field.input}
        aria-label={props.label}
        placeholder={props.placeholder}
        maxlength={props.maxLength}
        value={name()}
        onValueChange={(value) => setName(value)}
      />
      <Button type="submit" variant="primary" size="sm" disabled={name().trim() === ""}>
        {props.submitLabel}
      </Button>
    </form>
  );
}
