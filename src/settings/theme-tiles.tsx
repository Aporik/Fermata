import { Radio, RadioGroup } from "@ui-sdk/solid/radio";
import { For, Show } from "solid-js";
import { setTheme, type Theme, theme } from "../ui/theme";
import styles from "./theme-tiles.module.css";

const options: { value: Theme; label: string }[] = [
  { value: "system", label: "시스템" },
  { value: "light", label: "라이트" },
  { value: "dark", label: "다크" },
];

export function ThemeTiles() {
  return (
    <RadioGroup
      class={styles.tiles}
      aria-label="테마"
      value={theme()}
      onValueChange={(next) => next && setTheme(next)}
    >
      <For each={options}>
        {(option) => (
          <Radio class={styles.tile} value={option.value}>
            <span class={styles.shot} aria-hidden="true">
              <Show when={option.value !== "system" && option.value} fallback={<Split />}>
                {(scheme) => <MiniWindow scheme={scheme()} />}
              </Show>
            </span>
            <span class={styles.label}>{option.label}</span>
          </Radio>
        )}
      </For>
    </RadioGroup>
  );
}

function Split() {
  return (
    <>
      <MiniWindow scheme="light" />
      <span class={styles.slice}>
        <MiniWindow scheme="dark" />
      </span>
    </>
  );
}

/** Fermata's window in the colors of `scheme`, whichever theme the app shows. */
function MiniWindow(props: { scheme: "light" | "dark" }) {
  return (
    <span class={styles.window} style={{ "color-scheme": props.scheme }}>
      <span class={styles.topbar}>
        <span />
        <span />
      </span>
      <span class={styles.sidebar}>
        <span />
        <span />
        <span />
        <span />
      </span>
      <span class={styles.panel}>
        <span />
        <span />
        <span />
        <span />
        <span />
        <span />
      </span>
    </span>
  );
}
