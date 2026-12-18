import { For, Show } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Popover } from "../ui/components/popover";
import { Slider } from "../ui/components/slider";
import styles from "./speed.module.css";

/** In percent. */
const slowest = 25;
const fastest = 300;
const step = 5;
const quickSpeeds = [100, 125, 150, 200, 300];

export const formatSpeed = (percent: number) => `${(percent / 100).toFixed(2)}×`;

export const clampSpeed = (percent: number) => Math.min(Math.max(percent, slowest), fastest);

/** The playback speed, from a button in the player's controls. */
export function SpeedButton(props: {
  anchor?: Element;
  speed: number;
  onChange: (percent: number) => void;
}) {
  const change = (percent: number) => props.onChange(clampSpeed(percent));
  return (
    <Popover
      title="재생 속도"
      titleLook="hidden"
      side="top"
      align="end"
      anchor={props.anchor}
      sideOffset={30}
      trigger={(trigger) => (
        <IconButton {...trigger} icon="speed" label="재생 속도" keys="< >" shape="player" />
      )}
    >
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
    </Popover>
  );
}
