import { createSignal, For, onSettled, Show } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { Menu, MenuGroup, MenuRadio, MenuSeparator, MenuSub } from "../../ui/components/menu";
import { Slider } from "../../ui/components/slider";
import { formatClock } from "../../ui/format";
import type { Playback } from "./playback";
import styles from "./player.module.css";
import { captions, type Song } from "./watch-fixtures";

const speeds = ["0.75", "1", "1.25", "1.5"].map((value) => ({ value, label: `${value}배` }));
const qualities = [
  { value: "1080", label: "1080p" },
  { value: "720", label: "720p" },
  { value: "audio", label: "소리만" },
];

/** The controls of a player over a still picture. `playback` is a clock without media. */
export function Player(props: {
  poster?: string;
  playback: Playback;
  /** Drawn on the seek bar. */
  songs: Song[];
  onPrevious?: () => void;
  onNext?: () => void;
  panelOpen: boolean;
  onTogglePanel: () => void;
}) {
  const { position, duration, playing, seek, toggle } = props.playback;
  const [volume, setVolume] = createSignal(70);
  const [muted, setMuted] = createSignal(false);
  const [captionsOn, setCaptionsOn] = createSignal(true);
  const [speed, setSpeed] = createSignal("1");
  const [quality, setQuality] = createSignal("1080");
  let player: HTMLElement | undefined;

  onSettled(() => {
    const shortcut = (event: KeyboardEvent) => {
      const typing = (event.target as Element).matches('input:not([type="range"])');
      if (typing || event.ctrlKey) return;
      if (event.key === "k") toggle();
      if (event.key === "m") setMuted(!muted());
    };
    addEventListener("keydown", shortcut);
    return () => removeEventListener("keydown", shortcut);
  });

  return (
    <section
      ref={(element) => (player = element)}
      class={styles.player}
      data-playing={playing() ? "" : undefined}
      aria-label="플레이어"
    >
      <Show when={props.poster}>
        {(poster) => <img class={styles.poster} src={poster()} alt="" draggable="false" />}
      </Show>
      {/* The play button does the same for the keyboard. */}
      <div class={styles.surface} onClick={toggle} />
      <Show when={captionsOn()}>
        <p class={styles.caption}>{captions[Math.floor(position() / 4) % captions.length]}</p>
      </Show>
      <div class={styles.controls}>
        <div class={styles.seek}>
          <For each={props.songs}>
            {(song) => (
              <span
                class={styles.song}
                style={{
                  left: `${(song.start / duration) * 100}%`,
                  width: `${((song.end - song.start) / duration) * 100}%`,
                }}
              />
            )}
          </For>
          <Slider
            kind="seek"
            label="재생 위치"
            value={position()}
            max={duration}
            format={(value) => `${formatClock(value)} / ${formatClock(duration)}`}
            onChange={seek}
          />
        </div>
        <div class={styles.row}>
          <div class={styles.group}>
            <span class={styles.roomy}>
              <IconButton
                icon="previous"
                label="이전 영상"
                shape="player"
                disabled={!props.onPrevious}
                onClick={() => props.onPrevious?.()}
              />
            </span>
            <IconButton
              icon={playing() ? "pause" : "play"}
              label={playing() ? "일시정지" : "재생"}
              keys="K"
              shape="player"
              onClick={toggle}
            />
            <span class={styles.roomy}>
              <IconButton
                icon="next"
                label="다음 영상"
                shape="player"
                disabled={!props.onNext}
                onClick={() => props.onNext?.()}
              />
            </span>
          </div>
          <div class={[styles.group, styles.volume]}>
            <IconButton
              icon={muted() || volume() === 0 ? "muted" : "volume"}
              label={muted() ? "음소거 해제" : "음소거"}
              keys="M"
              shape="player"
              onClick={() => setMuted(!muted())}
            />
            <div class={styles.level}>
              <Slider
                kind="volume"
                label="음량"
                value={muted() ? 0 : volume()}
                max={100}
                format={(value) => `${value}%`}
                onChange={(value) => {
                  setMuted(false);
                  setVolume(value);
                }}
              />
            </div>
          </div>
          <p class={[styles.group, styles.time]}>
            {formatClock(position())} <span>/ {formatClock(duration)}</span>
          </p>
          <div class={[styles.group, styles.end]}>
            <IconButton
              icon="captions"
              label="자막"
              shape="player"
              aria-pressed={captionsOn() ? "true" : "false"}
              onClick={() => setCaptionsOn(!captionsOn())}
            />
            <Menu
              align="end"
              trigger={(trigger) => (
                <IconButton {...trigger} icon="settings" label="재생 설정" shape="player" />
              )}
            >
              <MenuGroup label="속도">
                <MenuRadio value={speed()} options={speeds} onChange={setSpeed} />
              </MenuGroup>
              <MenuSeparator />
              <MenuSub icon="manage" label="화질">
                <MenuRadio value={quality()} options={qualities} onChange={setQuality} />
              </MenuSub>
            </Menu>
            <span class={styles.roomy}>
              <IconButton
                icon="panelRight"
                label={props.panelOpen ? "오른쪽 패널 숨기기" : "오른쪽 패널 보기"}
                shape="player"
                onClick={() => props.onTogglePanel()}
              />
            </span>
            <IconButton
              icon="fullscreen"
              label="전체 화면"
              shape="player"
              onClick={() =>
                void (document.fullscreenElement
                  ? document.exitFullscreen()
                  : player?.requestFullscreen())
              }
            />
          </div>
        </div>
      </div>
    </section>
  );
}
