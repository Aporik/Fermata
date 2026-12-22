import { For } from "solid-js";
import styles from "./scene-switch.module.css";

const scenes = [
  ["busy", "Demo"],
  ["worst", "Worst case"],
  ["empty", "Empty"],
  ["one", "One"],
  ["many", "Many"],
] as const;

/** Swaps the data under Downloads. The URL keeps the choice, and the fixture starts over from it. */
export function SceneSwitch(props: { scene: string }) {
  const href = (scene: string) => {
    const url = new URL(location.href);
    url.searchParams.set("scene", scene);
    return url.href;
  };
  return (
    <nav class={styles.switch} aria-label="Fixture data">
      <For each={scenes}>
        {([scene, label]) => (
          <a href={href(scene)} aria-current={scene === props.scene ? "true" : undefined}>
            {label}
          </a>
        )}
      </For>
    </nav>
  );
}
