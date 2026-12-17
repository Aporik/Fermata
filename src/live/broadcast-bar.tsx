import { For, Show } from "solid-js";
import type { BarDto, SourceDto } from "../desktop/bindings";
import type { Tone } from "../ui/components/status";
import styles from "./broadcast-bar.module.css";

const tones = { vod: "neutral", recording: "live" } satisfies Record<SourceDto, Tone>;

function percent(seconds: number | null, end: number) {
  return `${((seconds ?? 0) / end) * 100}%`;
}

/**
 * A live item's broadcast from start to end, colored by the source each stretch comes from,
 * then what no version holds at a confident place. It explains itself, so it has no text.
 */
export function BroadcastBar(props: { bar: BarDto }) {
  const end = () => props.bar.end ?? 0;
  return (
    <div class={styles.bar} aria-hidden="true">
      <Show when={end() > 0}>
        <span class={styles.track} style={{ "flex-grow": String(end()) }}>
          <For each={props.bar.placed} keyed={false}>
            {(segment) => (
              <span
                class={styles.segment}
                data-tone={tones[segment().source]}
                style={{
                  left: percent(segment().start, end()),
                  width: percent((segment().end ?? 0) - (segment().start ?? 0), end()),
                }}
              />
            )}
          </For>
        </span>
      </Show>
      <For each={props.bar.unplaced} keyed={false}>
        {(unplaced) => (
          <span
            class={styles.unplaced}
            data-tone={tones[unplaced().source]}
            style={{ "flex-grow": String(unplaced().length ?? 0) }}
          />
        )}
      </For>
    </div>
  );
}
