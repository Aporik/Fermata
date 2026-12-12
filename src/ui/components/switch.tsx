import { Switch as BaseSwitch, SwitchThumb } from "@ui-sdk/solid/switch";
import styles from "./switch.module.css";

export function Switch(props: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label class={styles.label}>
      {props.label}
      <BaseSwitch
        class={styles.switch}
        checked={props.checked}
        disabled={props.disabled}
        onCheckedChange={(checked) => props.onChange(checked)}
      >
        <SwitchThumb class={styles.thumb} />
      </BaseSwitch>
    </label>
  );
}
