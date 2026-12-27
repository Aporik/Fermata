import { Radio, RadioIndicator } from "@ui-sdk/solid/radio";
import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import styles from "./radio-row.module.css";

/** One choice of a `RadioGroup` in a `SettingBox`. A press anywhere on its words picks it. */
export function RadioRow(props: {
  value: string;
  id?: string;
  disabled?: boolean;
  /** Dims the words, as for what this PC cannot run. */
  dimmed?: boolean;
  /** Stands before the words. */
  picture?: JSX.Element;
  name: JSX.Element;
  note?: JSX.Element;
  /** Acts on the choice without picking it. */
  children?: JSX.Element;
}) {
  return (
    <div class={styles.row}>
      <Radio
        class={styles.option}
        data-dimmed={props.dimmed ? "" : undefined}
        id={props.id}
        value={props.value}
        disabled={props.disabled}
      >
        <span class={styles.dot}>
          <RadioIndicator />
        </span>
        {props.picture}
        <span class={styles.words}>
          <span class={styles.name}>{props.name}</span>
          <Show when={props.note}>
            <span class={styles.note}>{props.note}</span>
          </Show>
        </span>
      </Radio>
      {props.children}
    </div>
  );
}
