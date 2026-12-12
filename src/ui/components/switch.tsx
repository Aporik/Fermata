import { Switch as BaseSwitch, SwitchThumb } from "@ui-sdk/solid/switch";
import styles from "./switch.module.css";

interface State {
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

/** The switch alone. Its container gives it a label. */
export function SwitchControl(props: State) {
  return (
    <BaseSwitch
      class={styles.switch}
      checked={props.checked}
      disabled={props.disabled}
      onCheckedChange={(checked) => props.onChange(checked)}
    >
      <SwitchThumb class={styles.thumb} />
    </BaseSwitch>
  );
}
