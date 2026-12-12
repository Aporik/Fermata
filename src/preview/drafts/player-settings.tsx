import { createSignal, Match, Switch } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { Popover, PopoverItem, PopoverRadio, PopoverSwitch } from "../../ui/components/popover";
import { Segmented } from "../../ui/components/segmented";
import { Slider } from "../../ui/components/slider";
import type { Playback } from "./playback";
import styles from "./player-settings.module.css";
import { captionTracks } from "./watch-fixtures";

const titles = { main: "재생 설정", captions: "자막", speed: "재생 속도" };
const slowest = 25;
const fastest = 300;
const speedStep = 5;
const quickSpeeds = [50, 100, 125, 150, 200].map((speed) => ({
  value: String(speed),
  label: String(speed / 100),
}));

export function formatSpeed(percent: number) {
  return `${percent / 100}배`;
}

export function PlayerSettings(props: {
  anchor?: Element;
  playback: Playback;
  language: string;
  onLanguageChange: (language: string) => void;
}) {
  const { speed, setSpeed } = props.playback;
  const [page, setPage] = createSignal<keyof typeof titles>("main");
  const [glow, setGlow] = createSignal(true);
  const [autoplay, setAutoplay] = createSignal(true);

  return (
    <Popover
      title={titles[page()]}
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
          <div>
            <PopoverSwitch icon="glow" label="조명 효과" checked={glow()} onChange={setGlow} />
            <PopoverSwitch
              icon="autoplay"
              label="자동 재생"
              checked={autoplay()}
              onChange={setAutoplay}
            />
            <PopoverItem
              icon="captions"
              label={titles.captions}
              value={captionTracks.find((track) => track.value === props.language)?.label}
              onSelect={() => setPage("captions")}
            />
            <PopoverItem
              icon="speed"
              label={titles.speed}
              value={formatSpeed(speed())}
              onSelect={() => setPage("speed")}
            />
          </div>
        </Match>
        <Match when={page() === "captions"}>
          <PopoverRadio
            label="자막 언어"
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
                onClick={() => setSpeed(Math.max(speed() - speedStep, slowest))}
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
                onClick={() => setSpeed(Math.min(speed() + speedStep, fastest))}
              />
            </div>
            <Segmented
              label="자주 쓰는 속도"
              value={String(speed())}
              options={quickSpeeds}
              onChange={(value) => setSpeed(Number(value))}
            />
          </div>
        </Match>
      </Switch>
    </Popover>
  );
}
