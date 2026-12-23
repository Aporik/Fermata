import { For, Show } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Slider } from "../ui/components/slider";
import styles from "./speed.module.css";

/** In percent. */
const slowest = 25;
const fastest = 300;
const step = 5;
const quickSpeeds = [100, 125, 150, 200, 300];

export const formatSpeed = (percent: number) => `${(percent / 100).toFixed(2)}×`;

export const clampSpeed = (percent: number) => Math.min(Math.max(percent, slowest), fastest);

/** What a list says the speed is. */
export const speedName = (percent: number) => (percent === 100 ? "보통" : formatSpeed(percent));

/** The playback speed: its value, a slider with a step on either side, and the usual speeds. */
export function SpeedPanel(props: { speed: number; onChange: (percent: number) => void }) {
  const change = (percent: number) => props.onChange(clampSpeed(percent));
  return (
    <div class={styles.speed}>
      <p class={styles.value}>{formatSpeed(props.speed)}</p>
      <div class={styles.steps}>
        <IconButton
          icon="minimize"
          label="느리게"
          variant="secondary"
          size="sm"
          disabled={props.speed <= slowest}
          onClick={() => change(props.speed - step)}
        />
        <Slider
          kind="field"
          label="재생 속도"
          value={props.speed}
          min={slowest}
          max={fastest}
          step={step}
          format={formatSpeed}
          onChange={change}
        />
        <IconButton
          icon="add"
          label="빠르게"
          variant="secondary"
          size="sm"
          disabled={props.speed >= fastest}
          onClick={() => change(props.speed + step)}
        />
      </div>
      <div class={styles.quick} role="group" aria-label="자주 쓰는 속도">
        <For each={quickSpeeds}>
          {(quick) => (
            <button
              type="button"
              aria-pressed={props.speed === quick ? "true" : "false"}
              onClick={() => change(quick)}
            >
              <span>{quick % 50 === 0 ? (quick / 100).toFixed(1) : quick / 100}</span>
              <Show when={quick === 100}>보통</Show>
            </button>
          )}
        </For>
      </div>
    </div>
  );
}
