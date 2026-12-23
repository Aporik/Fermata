import type { JSX } from "@solidjs/web";
import { toast } from "@ui-sdk/solid/toast";
import {
  createMemo,
  createSignal,
  createUniqueId,
  Errored,
  Loading,
  refresh,
  Show,
} from "solid-js";
import { Button, IconButton } from "./button";
import styles from "./setting-row.module.css";
import { SwitchControl, SwitchPlace } from "./switch";

/** Settings that belong together, under what they are for. */
export function SettingGroup(props: { title: string; children: JSX.Element }) {
  return (
    <section class={styles.group}>
      <h4 class={styles.title}>{props.title}</h4>
      {props.children}
    </section>
  );
}

export function SettingBox(props: { children: JSX.Element }) {
  return <div class={styles.box}>{props.children}</div>;
}

/** Shows `text` on hover, on focus and on a press. */
function Hint(props: { name: string; text: string }) {
  return (
    <IconButton size="xs" icon="info" label={`${props.name} 설명`} hint={props.text} toggleable />
  );
}

/** What a setting is called and what it does, with its control at the end. */
export function SettingRow(
  props: (
    | { name: JSX.Element; hint?: undefined }
    | {
        name: string;
        /** Helps but is not needed, so it waits in a tooltip beside the name. */
        hint: string;
      }
  ) & {
    note?: JSX.Element;
    /** Takes the full width under the row, such as what went wrong. */
    below?: JSX.Element;
    children?: JSX.Element;
  },
) {
  return (
    <div class={styles.row} data-setting-row="">
      <div class={styles.words}>
        <div class={styles.name}>
          {props.name}
          <Show when={props.hint !== undefined && props}>
            {(told) => <Hint name={told().name} text={told().hint} />}
          </Show>
        </div>
        <Show when={props.note}>
          <div class={styles.note}>{props.note}</div>
        </Show>
      </div>
      <div class={styles.control}>{props.children}</div>
      <Show when={props.below}>
        <div class={styles.below}>{props.below}</div>
      </Show>
    </div>
  );
}

/** A setting that is on or off. A press anywhere on its row switches it. */
export function SwitchRow(props: {
  id?: string;
  name: string;
  /** Helps but is not needed, so it waits in a tooltip beside the name. */
  hint?: string;
  /** `undefined` until it is read. */
  checked: boolean | undefined;
  onChange: (on: boolean) => void;
}) {
  const own = createUniqueId();
  const id = () => props.id ?? own;
  return (
    // Without `for`, a press would reach the button of the hint, which comes first.
    <label class={styles.row} for={id()} data-press="" data-setting-row="">
      <span class={styles.words}>
        <span class={styles.name}>
          {props.name}
          <Show when={props.hint}>{(hint) => <Hint name={props.name} text={hint()} />}</Show>
        </span>
      </span>
      <Show when={props.checked !== undefined} fallback={<SwitchPlace />}>
        <SwitchControl
          id={id()}
          label={props.name}
          checked={props.checked ?? false}
          onChange={(on) => props.onChange(on)}
        />
      </Show>
    </label>
  );
}

/** A `SwitchRow` that reads its state and saves each change. */
export function SavedSwitchRow(props: {
  name: string;
  read: () => Promise<boolean>;
  save: (on: boolean) => Promise<void>;
}) {
  const saved = createMemo(() => props.read());
  /** Shown while it is saved, so the switch answers at once and keeps the focus. */
  const [asked, setAsked] = createSignal<boolean>();
  async function change(on: boolean) {
    if (asked() !== undefined) return;
    setAsked(on);
    try {
      await props.save(on);
      await refresh(saved);
    } catch {
      toast.error("설정을 저장하지 못했어요.");
    } finally {
      setAsked(undefined);
    }
  }
  const row = (checked: boolean | undefined) => (
    <SwitchRow name={props.name} checked={checked} onChange={(on) => void change(on)} />
  );
  return (
    <Errored
      fallback={(_, retry) => (
        <SettingRow name={props.name} note="설정을 읽지 못했어요.">
          <Button size="sm" onClick={retry}>
            다시 시도
          </Button>
        </SettingRow>
      )}
    >
      <Loading fallback={row(undefined)}>{row(asked() ?? saved())}</Loading>
    </Errored>
  );
}
