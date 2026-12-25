import type { JSX } from "@solidjs/web";
import {
  Slider as SliderRoot,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
  type SliderValueChangeReason,
} from "@ui-sdk/solid/slider";
import { For } from "solid-js";
import { drawnHole, type Hole, keptMask } from "./holes";
import styles from "./slider.module.css";

/** Sits on media, so it stays white in both themes. */
export function Slider(props: {
  /** `field` fills its container, such as a popover on media. */
  kind: "seek" | "volume" | "field";
  label: string;
  value: number;
  min?: number;
  max: number;
  step?: number;
  format: (value: number) => string;
  /** `reason` tells a pointer, such as `drag` or `track-press`, from a key's `step-key`. */
  onChange: (value: number, reason: SliderValueChangeReason) => void;
  /** Stretches with nothing in them, in value units, hatched in place of the track and its fill. */
  holes?: readonly Hole[];
  /** Drawn on the track, over the fill and under the thumb. */
  marks?: JSX.Element;
}) {
  const min = () => props.min ?? 0;
  const drawn = (hole: Hole) => drawnHole(hole, min(), props.max);
  return (
    <SliderRoot
      class={styles.slider}
      data-kind={props.kind}
      data-holes={props.holes?.length ? "" : undefined}
      style={
        props.holes?.length ? { "--kept": keptMask(props.holes, min(), props.max) } : undefined
      }
      value={props.value}
      min={min()}
      max={props.max}
      step={props.step ?? 1}
      largeStep={10}
      format={props.format}
      onValueChange={(value, details) => props.onChange(value, details.reason)}
    >
      <SliderControl class={styles.control}>
        <SliderTrack class={styles.track}>
          <SliderIndicator class={styles.indicator} />
          <For each={props.holes ?? []}>
            {(hole) => (
              <span
                class={styles.hole}
                style={{ left: drawn(hole).from, right: `calc(100% - ${drawn(hole).to})` }}
                aria-hidden="true"
              />
            )}
          </For>
          {props.marks}
          <SliderThumb class={styles.thumb} aria-label={props.label} />
        </SliderTrack>
      </SliderControl>
    </SliderRoot>
  );
}
