import { For } from "solid-js";
import styles from "./choices.module.css";

/** Flat words to choose one of, for what a line of tabs would be too loud for. */
export function Choices<T extends string>(props: {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <div class={styles.choices} role="group" aria-label={props.label}>
      <For each={props.options} keyed={(option) => option.value}>
        {(option) => (
          <button
            type="button"
            class={styles.choice}
            aria-pressed={option().value === props.value ? "true" : "false"}
            onClick={() => props.onChange(option().value)}
          >
            {option().label}
          </button>
        )}
      </For>
    </div>
  );
}
