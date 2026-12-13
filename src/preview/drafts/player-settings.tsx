import { createSignal, For, Match, Show, Switch } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { Popover, PopoverItem, PopoverRadio, PopoverSwitch } from "../../ui/components/popover";
import { Slider } from "../../ui/components/slider";
import { fastest, slowest, type Playback } from "./playback";
import styles from "./player-settings.module.css";
import { autoplay, glow, setAutoplay, setGlow } from "./preferences";
import { captionTracks } from "./watch-fixtures";

const titles = { main: "재생 설정", captions: "자막 언어", speed: "재생 속도" };
const speedStep = 5;
const quickSpeeds = [100, 125, 150, 200, 300];

export const formatSpeed = (percent: number) => `${(percent / 100).toFixed(2)}×`;

export function PlayerSettings(props: {
  anchor?: Element;
  playback: Playback;
  language: string;
  onLanguageChange: (language: string) => void;
}) {
  const { speed, setSpeed } = props.playback;
  const [page, setPage] = createSignal<keyof typeof titles>("main");

  return (
    <Popover
      title={titles[page()]}
      titleLook="hidden"
      onBack={page() === "main" ? undefined : () => setPage("main")}
      onOpenChange={(open) => open && setPage("main")}
      side="top"
      align="end"
      anchor={props.anchor}
      sideOffset={30}
      trigger={(trigger) => (
        <IconButton {...trigger} icon="settings" label="재생 설정" shape="player" />
      )}
    >
      <Switch>
        <Match when={page() === "main"}>
          <PopoverSwitch icon="glow" label="조명 효과" checked={glow()} onChange={setGlow} />
          <PopoverSwitch
            icon="autoplay"
            label="자동 재생"
            checked={autoplay()}
            onChange={setAutoplay}
          />
          <PopoverItem
            icon="languages"
            label={titles.captions}
            value={captionTracks.find((track) => track.value === props.language)?.label}
            onSelect={() => setPage("captions")}
          />
          <PopoverItem
            icon="speed"
            label={titles.speed}
            value={speed() === 100 ? "보통" : formatSpeed(speed())}
            onSelect={() => setPage("speed")}
          />
        </Match>
        <Match when={page() === "captions"}>
          <PopoverRadio
            label={titles.captions}
            value={props.language}
            options={captionTracks}
            onChange={(language) => props.onLanguageChange(language)}
          />
        </Match>
        <Match when={page() === "speed"}>
          <div class={styles.speed}>
            <p class={styles.value}>{formatSpeed(speed())}</p>
            <div class={styles.steps}>
              <IconButton
                icon="minimize"
                label="느리게"
                variant="secondary"
                size="sm"
                disabled={speed() <= slowest}
                onClick={() => setSpeed(speed() - speedStep)}
              />
              <Slider
                kind="field"
                label="재생 속도"
                value={speed()}
                min={slowest}
                max={fastest}
                step={speedStep}
                format={formatSpeed}
                onChange={setSpeed}
              />
              <IconButton
                icon="add"
                label="빠르게"
                variant="secondary"
                size="sm"
                disabled={speed() >= fastest}
                onClick={() => setSpeed(speed() + speedStep)}
              />
            </div>
            <div class={styles.quick} role="group" aria-label="자주 쓰는 속도">
              <For each={quickSpeeds}>
                {(quick) => (
                  <button
                    type="button"
                    aria-pressed={speed() === quick ? "true" : "false"}
                    onClick={() => setSpeed(quick)}
                  >
                    <span>{quick % 50 === 0 ? (quick / 100).toFixed(1) : quick / 100}</span>
                    <Show when={quick === 100}>보통</Show>
                  </button>
                )}
              </For>
            </div>
          </div>
        </Match>
      </Switch>
    </Popover>
  );
}
