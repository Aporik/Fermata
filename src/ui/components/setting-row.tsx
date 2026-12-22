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
import { Button } from "./button";
import styles from "./setting-row.module.css";
import { SwitchControl, SwitchPlace } from "./switch";

/** Settings that belong together, under what they are for. */
export function SettingGroup(props: { title: string; note?: string; children: JSX.Element }) {
  return (
    <section class={styles.group}>
      <header>
        <h4 class={styles.title}>{props.title}</h4>
        <Show when={props.note}>
          <p class={styles.note}>{props.note}</p>
        </Show>
      </header>
      {props.children}
    </section>
  );
}

export function SettingBox(props: { children: JSX.Element }) {
  return <div class={styles.box}>{props.children}</div>;
}

/** What a setting is called and what it does, with its control at the end. */
export function SettingRow(props: {
  name: JSX.Element;
  note?: JSX.Element;
  /** Takes the full width under the row, such as what went wrong. */
  below?: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <div class={styles.row} data-setting-row="">
      <div class={styles.words}>
        <div class={styles.name}>{props.name}</div>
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
  note?: string;
  /** `undefined` until it is read. */
  checked: boolean | undefined;
  onChange: (on: boolean) => void;
}) {
  const note = createUniqueId();
  return (
    <label class={styles.row} data-press="" data-setting-row="">
      <span class={styles.words}>
        <span class={styles.name}>{props.name}</span>
        <Show when={props.note}>
          <span class={styles.note} id={note}>
            {props.note}
          </span>
        </Show>
      </span>
      <Show when={props.checked !== undefined} fallback={<SwitchPlace />}>
        <SwitchControl
          id={props.id}
          label={props.name}
          describedBy={props.note ? note : undefined}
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
  note?: string;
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
    <SwitchRow
      name={props.name}
      note={props.note}
      checked={checked}
      onChange={(on) => void change(on)}
    />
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
