import { createSignal, For, onSettled, Show } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { Icon, type IconName } from "../../ui/components/icon";
import { Slider } from "../../ui/components/slider";
import { formatClock } from "../../ui/format";
import { KeyboardHelp } from "./keyboard-help";
import type { Playback } from "./playback";
import { formatSpeed, PlayerSettings } from "./player-settings";
import styles from "./player.module.css";
import { glow, muted, panelOpen, setMuted, setPanelOpen, setVolume, volume } from "./preferences";
import { captionTracks, chatDensity, type Song } from "./watch-fixtures";

const curve = `M0 1 ${chatDensity
  .map((value, index) => `L${index / (chatDensity.length - 1)} ${1 - value}`)
  .join(" ")} L1 1Z`;

/** The controls of a player over a still picture. `playback` is a clock without media. */
export function Player(props: {
  poster?: string;
  playback: Playback;
  /** Drawn on the seek bar. */
  songs: Song[];
  onPrevious?: () => void;
  onNext?: () => void;
}) {
  const { position, duration, playing, speed, setSpeed, seek, toggle } = props.playback;
  const [captionsOn, setCaptionsOn] = createSignal(true);
  const [language, setLanguage] = createSignal("ko");
  const [helpOpen, setHelpOpen] = createSignal(false);
  const [hoverAt, setHoverAt] = createSignal<number>();
  // What a click on the picture or a shortcut just did. The controls show their own changes.
  const [feedback, setFeedback] = createSignal<{ icon: IconName; text?: string }>();
  const [row, setRow] = createSignal<HTMLElement>();
  let player: HTMLElement | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const caption = () => {
    const lines = captionTracks.find((track) => track.value === language())?.lines ?? [];
    return lines[Math.floor(position() / 4) % lines.length];
  };
  const songAt = (seconds: number) =>
    props.songs.find(({ start, end }) => seconds >= start && seconds < end);
  const nextSong = () => props.songs.find(({ start }) => start > position());

  function show(icon: IconName, text?: string) {
    clearTimeout(timer);
    setFeedback({ icon, text });
    timer = setTimeout(() => setFeedback(undefined), 700);
  }

  function togglePlaying() {
    show(playing() ? "pause" : "play");
    toggle();
  }

  function skip(seconds: number) {
    seek(position() + seconds);
    show(seconds < 0 ? "backward" : "forward", `${Math.abs(seconds)}초`);
  }

  function changeVolume(step: number) {
    const next = Math.min(Math.max((muted() ? 0 : volume()) + step, 0), 100);
    setMuted(false);
    setVolume(next);
    show(next === 0 ? "muted" : "volume", `${next}%`);
  }

  function changeSpeed(step: number) {
    const next = Math.min(Math.max(speed() + step, 25), 200);
    setSpeed(next);
    show("speed", formatSpeed(next));
  }

  function toggleFullscreen() {
    void (document.fullscreenElement ? document.exitFullscreen() : player?.requestFullscreen());
  }

  // Keys count by their place, so they also work while the keyboard writes Korean.
  const shortcuts: Record<string, () => void> = {
    KeyK: togglePlaying,
    Space: togglePlaying,
    ArrowLeft: () => skip(-5),
    ArrowRight: () => skip(5),
    KeyJ: () => skip(-10),
    KeyL: () => skip(10),
    ArrowUp: () => changeVolume(5),
    ArrowDown: () => changeVolume(-5),
    KeyM: () => {
      show(muted() ? "volume" : "muted");
      setMuted(!muted());
    },
    KeyF: toggleFullscreen,
    KeyC: () => setCaptionsOn(!captionsOn()),
    KeyT: () => setPanelOpen(!panelOpen()),
    "Shift+Comma": () => changeSpeed(-25),
    "Shift+Period": () => changeSpeed(25),
    "Shift+Slash": () => setHelpOpen(true),
  };

  onSettled(() => {
    const press = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      const target = event.target as Element;
      if (target.closest("input, textarea, dialog, [role='dialog'], [role='menu'], [popover]"))
        return;
      // A focused control keeps the keys that work it.
      if (event.code === "Space" && target.closest("button, a, [role='tab']")) return;
      if (event.code.startsWith("Arrow") && target.closest("[role='tab'], [role='radio'], li"))
        return;
      const run = shortcuts[(event.shiftKey ? "Shift+" : "") + event.code];
      if (!run) return;
      event.preventDefault();
      run();
    };
    addEventListener("keydown", press);
    return () => {
      clearTimeout(timer);
      removeEventListener("keydown", press);
    };
  });

  return (
    <>
      <section
        ref={(element) => (player = element)}
        class={styles.player}
        data-playing={playing() ? "" : undefined}
        data-glow={glow() ? "" : undefined}
        aria-label="플레이어"
      >
        <Show when={props.poster}>
          {(poster) => <img class={styles.poster} src={poster()} alt="" draggable="false" />}
        </Show>
        {/* The play button does the same for the keyboard. */}
        <div class={styles.surface} onClick={togglePlaying} onDblClick={toggleFullscreen} />
        <Show when={feedback()} keyed>
          {(shown) => (
            <p class={styles.feedback} role="status">
              <Icon name={shown.icon} size={26} />
              {shown.text}
            </p>
          )}
        </Show>
        <Show when={captionsOn()}>
          <p class={styles.caption}>{caption()}</p>
        </Show>
        <div class={styles.controls}>
          <div
            class={styles.seek}
            onPointerMove={(event) => {
              const bar = event.currentTarget.getBoundingClientRect();
              const part = Math.min(Math.max((event.clientX - bar.left) / bar.width, 0), 1);
              setHoverAt(part * duration);
            }}
            onPointerLeave={() => setHoverAt(undefined)}
          >
            <Show when={props.songs.length > 0}>
              <svg
                class={styles.density}
                viewBox="0 0 1 1"
                preserveAspectRatio="none"
                aria-hidden="true"
              >
                <path d={curve} />
              </svg>
            </Show>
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
            <Show when={hoverAt() !== undefined}>
              <div
                class={styles.hover}
                style={{ "--at": hoverAt()! / duration }}
                aria-hidden="true"
              >
                <Show when={songAt(hoverAt()!)}>
                  {(song) => (
                    <span class={styles.hoverSong}>
                      <b>{song().title}</b>
                      {song().artist}
                    </span>
                  )}
                </Show>
                <span class={styles.hoverTime}>{formatClock(hoverAt()!)}</span>
              </div>
            </Show>
            <Slider
              kind="seek"
              label="재생 위치"
              value={position()}
              max={duration}
              format={(value) => `${formatClock(value)} / ${formatClock(duration)}`}
              onChange={seek}
            />
          </div>
          <div class={styles.row} ref={setRow}>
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
                  label={nextSong() ? "다음 곡 · 우클릭하면 다음 영상" : "다음 영상"}
                  shape="player"
                  disabled={!nextSong() && !props.onNext}
                  onClick={() => {
                    const song = nextSong();
                    if (song) seek(song.start);
                    else props.onNext?.();
                  }}
                  onContextMenu={(event: MouseEvent) => {
                    event.preventDefault();
                    props.onNext?.();
                  }}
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
              <Show when={speed() !== 100}>
                <span>· {formatSpeed(speed())}</span>
              </Show>
            </p>
            <div class={[styles.group, styles.end]}>
              <IconButton
                icon="captions"
                label="자막"
                keys="C"
                shape="player"
                aria-pressed={captionsOn() ? "true" : "false"}
                onClick={() => setCaptionsOn(!captionsOn())}
              />
              <PlayerSettings
                anchor={row()}
                playback={props.playback}
                language={language()}
                onLanguageChange={(value) => {
                  setLanguage(value);
                  setCaptionsOn(true);
                }}
              />
              <span class={styles.roomy}>
                <IconButton
                  icon="panelRight"
                  label={panelOpen() ? "오른쪽 패널 숨기기" : "오른쪽 패널 보기"}
                  keys="T"
                  shape="player"
                  onClick={() => setPanelOpen(!panelOpen())}
                />
              </span>
              <IconButton
                icon="fullscreen"
                label="전체 화면"
                keys="F"
                shape="player"
                onClick={toggleFullscreen}
              />
            </div>
          </div>
        </div>
      </section>
      {/* Outside the player, so it follows the theme. */}
      <KeyboardHelp open={helpOpen()} onOpenChange={setHelpOpen} />
    </>
  );
}
