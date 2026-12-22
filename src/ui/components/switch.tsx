import { Switch as BaseSwitch, SwitchThumb } from "@ui-sdk/solid/switch";
import skeleton from "./skeleton.module.css";
import styles from "./switch.module.css";

interface State {
  id?: string;
  /** Read aloud. Leave it out inside a `label`. */
  label?: string;
  /** The ID of what explains it. */
  describedBy?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}

export function Switch(props: State & { label: string }) {
  return (
    <label class={styles.label}>
      {props.label}
      <SwitchControl checked={props.checked} disabled={props.disabled} onChange={props.onChange} />
    </label>
  );
}

/** Holds the place of a switch whose state is still being read, so it shows neither on nor off. */
export function SwitchPlace() {
  return (
    <span class={skeleton.place} role="status" aria-label="설정 불러오는 중">
      <span class={[styles.switch, styles.place]} />
    </span>
  );
}

/** The switch alone. Its container gives it a label. */
export function SwitchControl(props: State) {
  return (
    <BaseSwitch
      class={styles.switch}
      id={props.id}
      aria-label={props.label}
      aria-describedby={props.describedBy}
      checked={props.checked}
      disabled={props.disabled}
      onCheckedChange={(checked) => props.onChange(checked)}
    >
      <SwitchThumb class={styles.thumb} />
    </BaseSwitch>
  );
}
