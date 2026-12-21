import styles from "./name-input.module.css";

/** A change of a name under way. */
export interface Rename {
  label: string;
  /** Gets the new name, or nothing when it stays. */
  onEnd: (name: string | undefined) => void;
}

/** Changes a name in its place. Enter or a click elsewhere saves, and Escape keeps the old name. */
export function NameInput(props: Rename & { value: string }) {
  let canceled = false;
  return (
    <input
      class={styles.input}
      aria-label={props.label}
      value={props.value}
      // The menu gives the focus back first.
      ref={(input) => void setTimeout(() => input.select())}
      onKeyDown={(event) => {
        // An input method also ends its composition with these keys.
        if (event.isComposing) return;
        if (event.key === "Escape") canceled = true;
        if (event.key === "Escape" || event.key === "Enter") event.currentTarget.blur();
      }}
      onBlur={(event) => {
        const name = event.currentTarget.value.trim();
        props.onEnd(name && !canceled && name !== props.value ? name : undefined);
      }}
    />
  );
}
