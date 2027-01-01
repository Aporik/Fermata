import { createSignal, Match, Show, Switch, useContext } from "solid-js";
import type { CaptionMode } from "../desktop/bindings";
import { IconButton } from "../ui/components/button";
import { Popover, PopoverItem, PopoverRadio, PopoverSwitch } from "../ui/components/popover";
import type { PageRecognition } from "./captions/recognition";
import { RecognitionNote, RecognitionStatus } from "./captions/recognition-status";
import { SpeedPanel, speedName } from "./speed";
import { TranslationStatus } from "./translation/status";
import { TranslationContext } from "./translation/translation";

type Shown = Exclude<CaptionMode, "off">;

/** What the captions show, once they are on. */
export const captionLanguages: { value: Shown; label: string }[] = [
  { value: "original", label: "원문" },
  { value: "korean", label: "한국어" },
  { value: "both", label: "원문+한국어" },
];

/** A switch of the page that the player's settings also hold. */
export interface Choice {
  on: boolean;
  toggle: () => void;
}

/**
 * The settings of the player, from one button in its controls: the light around the picture, going
 * on through a list, what the captions show and the speed. Each shows only where the page has it,
 * and the button only while one of them does.
 */
export function SettingsButton(props: {
  anchor?: Element;
  light?: Choice;
  autoplay?: Choice;
  /** The video has captions to show. */
  captions: boolean;
  /** The captions that this PC can make for it. */
  recognition?: PageRecognition;
  /** In percent. Left out where playback has one speed, as at a live edge. */
  speed?: { value: number; set: (percent: number) => void };
}) {
  const translation = useContext(TranslationContext);
  const [open, setOpen] = createSignal(false);
  const [page, setPage] = createSignal<"자막" | "재생 속도">();
  /** What the captions show now. Nothing while they are off, so any choice turns them on. */
  const shown = () => captionLanguages.find(({ value }) => value === translation.captionMode());
  const hasCaptionPage = () => props.captions || props.recognition?.offered();
  const any = () => props.light || props.autoplay || hasCaptionPage() || props.speed;
  return (
    <Show when={any()}>
      <Popover
        open={open()}
        onOpenChange={(next) => {
          // Every opening starts from the list.
          if (next) setPage(undefined);
          setOpen(next);
        }}
        title={page() ?? "설정"}
        titleLook="hidden"
        onBack={page() ? () => setPage(undefined) : undefined}
        side="top"
        align="end"
        anchor={props.anchor}
        sideOffset={32}
        trigger={(trigger) => (
          <IconButton {...trigger} icon="settings" label="설정" shape="player" />
        )}
      >
        <Switch>
          <Match when={page() === "자막"}>
            <Show when={props.recognition}>
              {(recognition) => <RecognitionStatus recognition={recognition()} />}
            </Show>
            {/* Without captions to come it would change nothing. */}
            <Show when={props.captions || props.recognition?.expected()}>
              <TranslationStatus mode={translation.captionMode()} />
              <PopoverRadio
                label="자막"
                value={shown()?.value}
                options={captionLanguages}
                onChange={(chosen) => void translation.chooseCaptions(chosen)}
              />
            </Show>
            <Show when={props.recognition}>
              {(recognition) => <RecognitionNote recognition={recognition()} />}
            </Show>
          </Match>
          <Match when={page() === "재생 속도" && props.speed}>
            {(speed) => <SpeedPanel speed={speed().value} onChange={speed().set} />}
          </Match>
          <Match when={true}>
            <Show when={props.light}>
              {(light) => (
                <PopoverSwitch
                  icon="light"
                  label="조명 효과"
                  checked={light().on}
                  onChange={() => light().toggle()}
                />
              )}
            </Show>
            <Show when={props.autoplay}>
              {(autoplay) => (
                <PopoverSwitch
                  icon="autoplay"
                  label="자동 재생"
                  checked={autoplay().on}
                  onChange={() => autoplay().toggle()}
                />
              )}
            </Show>
            <Show when={hasCaptionPage()}>
              <PopoverItem
                icon="languages"
                label="자막"
                value={props.captions ? (shown()?.label ?? "꺼짐") : "없음"}
                onSelect={() => setPage("자막")}
              />
            </Show>
            <Show when={props.speed}>
              {(speed) => (
                <PopoverItem
                  icon="speed"
                  label="재생 속도"
                  value={speedName(speed().value)}
                  onSelect={() => setPage("재생 속도")}
                />
              )}
            </Show>
          </Match>
        </Switch>
      </Popover>
    </Show>
  );
}
