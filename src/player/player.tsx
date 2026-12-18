import { createEffect, createSignal, onSettled, Show } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Icon, type IconName } from "../ui/components/icon";
import { Slider } from "../ui/components/slider";
import { formatClock } from "../ui/format";
import { KeyboardHelp } from "./keyboard-help";
import { clampSpeed, formatSpeed, SpeedButton } from "./speed";
import styles from "./player.module.css";

// The person's volume carries from one item to the next. In percent.
const [volume, setVolume] = createSignal(100);
const [muted, setMuted] = createSignal(false);

/** Plays one file in the webview's own `<video>`, with its controls and shortcuts. */
export function Player(props: {
  src: string;
  onError: () => void;
  /** Seconds into the file, as playback moves. */
  onPosition?: (seconds: number) => void;
  /** Hands out the seek, for links such as note timestamps. */
  onSeeker?: (seek: (seconds: number) => void) => void;
}) {
  const [position, setPosition] = createSignal(0);
  const [duration, setDuration] = createSignal(0);
  const [playing, setPlaying] = createSignal(false);
  /** In percent. */
  const [speed, setSpeed] = createSignal(100);
  const [helpOpen, setHelpOpen] = createSignal(false);
  const [hoverAt, setHoverAt] = createSignal<number>();
  // What a click on the picture or a shortcut just did. The controls show their own changes.
  const [feedback, setFeedback] = createSignal<{ icon: IconName; text?: string }>();
  const [row, setRow] = createSignal<HTMLElement>();
  const [video, setVideo] = createSignal<HTMLVideoElement>();
  let player: HTMLElement | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  createEffect(
    () => ({ element: video(), level: volume(), mute: muted() }),
    ({ element, level, mute }) => {
      if (!element) return;
      element.volume = level / 100;
      element.muted = mute;
    },
  );
  createEffect(
    () => ({ element: video(), rate: speed() / 100 }),
    ({ element, rate }) => {
      if (!element) return;
      // A new source starts at the default rate.
      element.defaultPlaybackRate = rate;
      element.playbackRate = rate;
    },
  );

  function show(icon: IconName, text?: string) {
    clearTimeout(timer);
    setFeedback({ icon, text });
    timer = setTimeout(() => setFeedback(undefined), 700);
  }

  function toggle() {
    const element = video();
    if (!element) return;
    if (element.paused) void element.play().catch(() => undefined);
    else element.pause();
  }

  function togglePlaying() {
    show(playing() ? "pause" : "play");
    toggle();
  }

  function seek(seconds: number) {
    // The element itself stops at its end, which a file without a duration does not tell.
    const element = video();
    if (element) element.currentTime = Math.max(seconds, 0);
  }
  props.onSeeker?.(seek);

  function skip(seconds: number) {
    seek(position() + seconds);
    show(seconds < 0 ? "backward" : "forward", `${Math.abs(seconds)}초`);
  }

  function setLevel(percent: number) {
    setMuted(false);
    setVolume(percent);
  }

  function changeVolume(step: number) {
    const next = Math.min(Math.max((muted() ? 0 : volume()) + step, 0), 100);
    setLevel(next);
    show(next === 0 ? "muted" : "volume", `${next}%`);
  }

  function toggleMuted() {
    show(muted() ? "volume" : "muted");
    setMuted(!muted());
  }

  function changeSpeed(step: number) {
    const next = clampSpeed(speed() + step);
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
    KeyM: toggleMuted,
    KeyF: toggleFullscreen,
    "Shift+Comma": () => changeSpeed(-25),
    "Shift+Period": () => changeSpeed(25),
    "Shift+Slash": () => setHelpOpen(true),
  };

  onSettled(() => {
    const press = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      if (!(event.target instanceof Element)) return;
      const target = event.target;
      if (target.closest("input, textarea, dialog, [role='dialog'], [role='menu'], [popover]"))
        return;
      // A focused control keeps the keys that work it.
      if (event.code === "Space" && target.closest("button, a, [role='tab']")) return;
      if (event.code.startsWith("Arrow") && target.closest("[role='slider']")) return;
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
        aria-label="플레이어"
      >
        <video
          ref={setVideo}
          class={styles.video}
          src={props.src}
          preload="metadata"
          autoplay
          onTimeUpdate={(event) => {
            setPosition(event.currentTarget.currentTime);
            props.onPosition?.(event.currentTarget.currentTime);
          }}
          onDurationChange={(event) => {
            const seconds = event.currentTarget.duration;
            setDuration(Number.isFinite(seconds) ? seconds : 0);
          }}
          onPlay={() => setPlaying(true)}
          onPause={() => setPlaying(false)}
          onError={() => props.onError()}
        />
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
        <div class={styles.controls}>
          <div
            class={styles.seek}
            onPointerMove={(event) => {
              const bar = event.currentTarget.getBoundingClientRect();
              const part = Math.min(Math.max((event.clientX - bar.left) / bar.width, 0), 1);
              setHoverAt(part);
            }}
            onPointerLeave={() => setHoverAt(undefined)}
          >
            <Show when={duration() > 0 ? hoverAt() : undefined}>
              {(part) => (
                <div class={styles.hover} style={{ "--at": part() }} aria-hidden="true">
                  <span class={styles.hoverTime}>{formatClock(part() * duration())}</span>
                </div>
              )}
            </Show>
            <Slider
              kind="seek"
              label="재생 위치"
              value={position()}
              max={duration()}
              format={(value) => `${formatClock(value)} / ${formatClock(duration())}`}
              onChange={(seconds) => {
                if (duration()) seek(seconds);
              }}
            />
          </div>
          <div class={styles.row} ref={setRow}>
            <div class={styles.group}>
              <IconButton
                icon={playing() ? "pause" : "play"}
                label={playing() ? "일시정지" : "재생"}
                keys="K"
                shape="player"
                onClick={toggle}
              />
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
                  onChange={setLevel}
                />
              </div>
            </div>
            <p class={[styles.group, styles.time]}>
              {formatClock(position())} <span>/ {formatClock(duration())}</span>
              <Show when={speed() !== 100}>
                <span>· {formatSpeed(speed())}</span>
              </Show>
            </p>
            <div class={[styles.group, styles.end]}>
              <SpeedButton anchor={row()} speed={speed()} onChange={setSpeed} />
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
