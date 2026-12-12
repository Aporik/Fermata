import {
  Slider as SliderRoot,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
} from "@ui-sdk/solid/slider";
import styles from "./slider.module.css";

/** Sits on media, so it stays white in both themes. */
export function Slider(props: {
  kind: "seek" | "volume";
  label: string;
  value: number;
  max: number;
  format: (value: number) => string;
  onChange: (value: number) => void;
}) {
  return (
    <SliderRoot
      class={styles.slider}
      data-kind={props.kind}
      value={props.value}
      max={props.max}
      step={1}
      largeStep={10}
      format={props.format}
      onValueChange={(value) => props.onChange(value)}
    >
      <SliderControl class={styles.control}>
        <SliderTrack class={styles.track}>
          <SliderIndicator class={styles.indicator} />
          <SliderThumb class={styles.thumb} aria-label={props.label} />
        </SliderTrack>
      </SliderControl>
    </SliderRoot>
  );
}
