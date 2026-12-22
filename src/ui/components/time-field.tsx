import { createSignal, flush, For, Show } from "solid-js";
import { formatClock, parseClock } from "../format";
import { IconButton } from "./button";
import type { IconName } from "./icon";
import { motion } from "../motion";
import styles from "./time-field.module.css";

/**
 * A time in seconds that turns into a text field in place. Enter on a time it cannot read shakes
 * the field and keeps it open. Leaving the field drops such a time.
 */
export function TimeField(props: {
  label: string;
  value: number;
  max: number;
  /**
   * `value` only stands in for a time not set yet, so confirming the same time with Enter or a
   * preset still changes it. Leaving the field does not.
   */
  unset?: boolean;
  onChange: (seconds: number) => void;
  /**
   * Buttons that set a known time while the field is open. They go to the end of a flex row. One
   * with `select` in place of `seconds` handles the press itself.
   */
  presets?: ({ icon: IconName; label: string } & (
    | { seconds: () => number }
    | { select: () => void }
  ))[];
}) {
  const [draft, setDraft] = createSignal<string>();
  let chip: HTMLButtonElement | undefined;

  function read(text: string | undefined) {
    const seconds = text === undefined ? undefined : parseClock(text);
    return seconds !== undefined && seconds <= props.max ? seconds : undefined;
  }

  function close(seconds: number | undefined, confirmed = false) {
    setDraft(undefined);
    if (seconds !== undefined && ((confirmed && props.unset) || seconds !== props.value))
      props.onChange(seconds);
  }

  function closeAndReturn(seconds: number | undefined) {
    close(seconds, true);
    flush();
    chip?.focus();
  }

  return (
    <Show
      when={draft() !== undefined}
      fallback={
        <button
          ref={(element) => (chip = element)}
          type="button"
          class={styles.chip}
          data-long={props.max >= 3600 ? "" : undefined}
          aria-label={`${props.label} ${formatClock(props.value)}`}
          onClick={() => setDraft(formatClock(props.value))}
        >
          {formatClock(props.value)}
        </button>
      }
    >
      <span
        class={styles.open}
        data-time-open
        onFocusOut={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null))
            close(read(draft()));
        }}
        onKeyDown={(event) => {
          if (event.key !== "Escape") return;
          event.stopPropagation();
          closeAndReturn(undefined);
        }}
      >
        <input
          ref={(element) => queueMicrotask(() => element.select())}
          class={styles.input}
          data-long={props.max >= 3600 ? "" : undefined}
          aria-label={props.label}
          aria-invalid={read(draft()) === undefined ? "true" : undefined}
          value={draft()}
          onInput={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter") return;
            // The key would press the button that takes the focus.
            event.preventDefault();
            const seconds = read(draft());
            if (seconds === undefined) shake(event.currentTarget);
            else closeAndReturn(seconds);
          }}
        />
        <Show when={props.presets}>
          <span class={styles.presets}>
            <For each={props.presets}>
              {(preset) => (
                <IconButton
                  icon={preset.icon}
                  label={preset.label}
                  size="sm"
                  onClick={() => {
                    if ("select" in preset) {
                      closeAndReturn(undefined);
                      preset.select();
                    } else closeAndReturn(Math.floor(preset.seconds()));
                  }}
                />
              )}
            </For>
          </span>
        </Show>
      </span>
    </Show>
  );
}

function shake(field: HTMLElement) {
  const timing = motion(280, "ease-out");
  if (timing) field.animate({ translate: ["0", "-4px", "4px", "-3px", "2px", "0"] }, timing);
}
