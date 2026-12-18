import { createSignal, onSettled, Show } from "solid-js";
import type { ItemId, Playable } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { IconButton } from "../ui/components/button";
import { Icon, type IconName } from "../ui/components/icon";
import { Slider } from "../ui/components/slider";
import { ItemWork } from "../organize/item-work";
import { formatClock } from "../ui/format";
import { ChatBeside } from "./chat/chat-panel";
import type { PlayerSource } from "./source";
import styles from "./player.module.css";

/** Plays an item's representative version in the webview's own `<video>`. */
export function PlayerScreen(props: { item: ItemId; source: PlayerSource }) {
  const [playable, setPlayable] = createSignal<Playable>();
  const [problem, setProblem] = createSignal<string>();
  const [position, setPosition] = createSignal(0);
  const [duration, setDuration] = createSignal(0);
  const [playing, setPlaying] = createSignal(false);
  /** In percent. */
  const [volume, setVolume] = createSignal(100);
  const [muted, setMuted] = createSignal(false);
  // What a click on the picture or a shortcut just did. The controls show their own changes.
  const [feedback, setFeedback] = createSignal<{
    icon: IconName;
    text?: string;
  }>();
  let player: HTMLElement | undefined;
  let video: HTMLVideoElement | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function show(icon: IconName, text?: string) {
    clearTimeout(timer);
    setFeedback({ icon, text });
    timer = setTimeout(() => setFeedback(undefined), 700);
  }

  function toggle() {
    if (!video) return;
    if (video.paused) void video.play().catch(() => undefined);
    else video.pause();
  }

  function togglePlaying() {
    show(playing() ? "pause" : "play");
    toggle();
  }

  function seek(seconds: number) {
    // The element itself stops at its end, which a file without a duration does not tell.
    if (video) video.currentTime = Math.max(seconds, 0);
  }

  function skip(seconds: number) {
    seek(position() + seconds);
    show(seconds < 0 ? "backward" : "forward", `${Math.abs(seconds)}초`);
  }

  function applyVolume(percent: number, mute: boolean) {
    if (!video) return;
    video.volume = percent / 100;
    video.muted = mute;
  }

  function changeVolume(step: number) {
    const next = Math.min(Math.max((muted() ? 0 : volume()) + step, 0), 100);
    applyVolume(next, false);
    show(next === 0 ? "muted" : "volume", `${next}%`);
  }

  function toggleMuted() {
    show(muted() ? "volume" : "muted");
    applyVolume(volume(), !muted());
  }

  function toggleFullscreen() {
    void (document.fullscreenElement
      ? document.exitFullscreen()
      : player?.requestFullscreen());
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
  };

  onSettled(() => {
    let disposed = false;
    props.source.playable(props.item).then(
      (found) => {
        if (!disposed) setPlayable(found);
      },
      (error: unknown) => {
        if (!disposed) setProblem(String(error));
      },
    );
    const press = (event: KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.ctrlKey ||
        event.altKey ||
        event.metaKey
      )
        return;
      const target = event.target as Element;
      if (
        target.closest(
          "input, textarea, dialog, [role='dialog'], [role='menu'], [popover]",
        )
      )
        return;
      // A focused control keeps the keys that work it.
      if (event.code === "Space" && target.closest("button, a, [role='tab']"))
        return;
      if (event.code.startsWith("Arrow") && target.closest("[role='slider']"))
        return;
      const run = shortcuts[(event.shiftKey ? "Shift+" : "") + event.code];
      if (!run) return;
      event.preventDefault();
      run();
    };
    addEventListener("keydown", press);
    return () => {
      disposed = true;
      clearTimeout(timer);
      removeEventListener("keydown", press);
    };
  });

  return (
    <div class={styles.screen}>
      <header class={styles.header}>
        <IconButton
          icon="chevronLeft"
          label="뒤로"
          onClick={() => history.back()}
        />
        <Show when={playable()}>
          {(found) => <h1 class={styles.title}>{found().title}</h1>}
        </Show>
      </header>
      <Show when={problem()}>
        {(text) => <Alert tone="danger" title={text()} />}
      </Show>
      <Show when={playable()}>
        {(found) => (
          <>
            <ChatBeside
              item={props.item}
              version={found().version}
              position={position()}
              source={props.source.chat}
            >
              <section
                ref={(element) => (player = element)}
                class={styles.player}
                data-playing={playing() ? "" : undefined}
                aria-label="플레이어"
              >
                <video
                  ref={(element) => (video = element)}
                  class={styles.video}
                  src={props.source.mediaUrl(props.item, found().version)}
                  preload="metadata"
                  autoplay
                  onTimeUpdate={(event) =>
                    setPosition(event.currentTarget.currentTime)
                  }
                  onDurationChange={(event) => {
                    const seconds = event.currentTarget.duration;
                    setDuration(Number.isFinite(seconds) ? seconds : 0);
                  }}
                  onPlay={() => setPlaying(true)}
                  onPause={() => setPlaying(false)}
                  onVolumeChange={(event) => {
                    setVolume(Math.round(event.currentTarget.volume * 100));
                    setMuted(event.currentTarget.muted);
                  }}
                  onError={() =>
                    setProblem("이 파일을 앱에서 재생할 수 없어요.")
                  }
                />
                {/* The play button does the same for the keyboard. */}
                <div
                  class={styles.surface}
                  onClick={togglePlaying}
                  onDblClick={toggleFullscreen}
                />
                <Show when={feedback()} keyed>
                  {(shown) => (
                    <p class={styles.feedback} role="status">
                      <Icon name={shown.icon} size={26} />
                      {shown.text}
                    </p>
                  )}
                </Show>
                <div class={styles.controls}>
                  <div class={styles.seek}>
                    <Slider
                      kind="seek"
                      label="재생 위치"
                      value={position()}
                      max={duration()}
                      format={(value) =>
                        `${formatClock(value)} / ${formatClock(duration())}`
                      }
                      onChange={(seconds) => {
                        if (duration()) seek(seconds);
                      }}
                    />
                  </div>
                  <div class={styles.row}>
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
                        onClick={() => applyVolume(volume(), !muted())}
                      />
                      <div class={styles.level}>
                        <Slider
                          kind="volume"
                          label="음량"
                          value={muted() ? 0 : volume()}
                          max={100}
                          format={(value) => `${value}%`}
                          onChange={(value) => applyVolume(value, false)}
                        />
                      </div>
                    </div>
                    <p class={[styles.group, styles.time]}>
                      {formatClock(position())}{" "}
                      <span>/ {formatClock(duration())}</span>
                    </p>
                    <div class={[styles.group, styles.end]}>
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
            </ChatBeside>
            <ItemWork item={props.item} position={position()} onSeek={seek} />
          </>
        )}
      </Show>
    </div>
  );
}
