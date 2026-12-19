import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Icon, type IconName } from "../ui/components/icon";
import { Slider } from "../ui/components/slider";
import type { Tone } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Deck, type Piece } from "./deck";
import { KeyboardHelp } from "./keyboard-help";
import { clampSpeed, formatSpeed, SpeedButton } from "./speed";
import { nextStart, playingAt, previousStart, type Track } from "./tracks";
import styles from "./player.module.css";

// The person's volume carries from one item to the next. In percent.
const [volume, setVolume] = createSignal(100);
const [muted, setMuted] = createSignal(false);

/** One bar played across files, such as a live item's broadcast. */
export interface Program {
  /** Seconds of the whole bar. */
  length: number;
  /** Sorted, with gaps where nothing plays. */
  pieces: (Piece & { tone: Tone })[];
}

/** What the page around the player works it with. */
export interface PlayerControls {
  /** Seeks, for links such as note timestamps. `play` also starts playback. */
  seek: (seconds: number, play?: boolean) => void;
}

/**
 * Plays one file, or a program of several, in the webview's own `<video>`, with its controls
 * and shortcuts. A `program` plays in place of `src`.
 */
export function Player(props: {
  src?: string;
  program?: Program;
  /** Seconds where playback starts, as a saved position. */
  start?: number;
  /** Songs on the bar, by start. Previous and Next move between them. */
  tracks?: Track[];
  /** The factor that turns a loud item down, at most 1. Every file of a program shares it. */
  gain?: number;
  onError: () => void;
  /** Keeps a PNG of the picture, given as base64, at `seconds`. Shows the screenshot button. */
  onScreenshot?: (png: string, seconds: number) => Promise<void>;
  /** Seconds into the file, or on the program's bar, as playback moves. */
  onPosition?: (seconds: number) => void;
  /** Seconds of the file or the program, 0 until known. */
  onLength?: (seconds: number) => void;
  onPlaying?: (playing: boolean) => void;
  onControls?: (controls: PlayerControls) => void;
}) {
  const [position, setPosition] = createSignal(0);
  const [fileLength, setFileLength] = createSignal(0);
  const duration = createMemo(() => props.program?.length ?? fileLength());
  createEffect(duration, (seconds) => {
    props.onLength?.(seconds);
  });
  const [playing, setPlaying] = createSignal(false);
  /** In percent. */
  const [speed, setSpeed] = createSignal(100);
  const [helpOpen, setHelpOpen] = createSignal(false);
  const [hoverAt, setHoverAt] = createSignal<number>();
  // What a click on the picture or a shortcut just did. The controls show their own changes.
  const [feedback, setFeedback] = createSignal<{ icon: IconName; text?: string }>();
  const [row, setRow] = createSignal<HTMLElement>();
  const [deck, setDeck] = createSignal<Deck>();
  // A lone file runs to wherever its element ends.
  const pieces = createMemo<Piece[]>(
    () =>
      props.program?.pieces ??
      (props.src ? [{ start: 0, end: Infinity, picture: props.src, at: 0 }] : []),
  );
  // Colored by source only when more than one plays.
  const sources = createMemo(() => {
    const shown = props.program?.pieces ?? [];
    return shown.some((piece) => piece.tone !== shown[0].tone) ? shown : [];
  });
  let player: HTMLElement | undefined;
  let host: HTMLElement | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  createEffect(
    () => ({ played: deck(), level: volume(), mute: muted() }),
    ({ played, level, mute }) => played?.setVolume(level / 100, mute),
  );
  createEffect(
    () => ({ played: deck(), rate: speed() / 100 }),
    ({ played, rate }) => played?.setRate(rate),
  );
  // After the volume and the rate, which the new files start with.
  createEffect(
    () => ({ played: deck(), list: pieces(), start: props.start }),
    ({ played, list, start }) => {
      setFileLength(0);
      played?.load(list, start);
    },
  );
  createEffect(
    () => ({ played: deck(), gain: props.gain ?? 1 }),
    ({ played, gain }) => played?.setGain(gain),
  );

  function show(icon: IconName, text?: string) {
    clearTimeout(timer);
    setFeedback({ icon, text });
    timer = setTimeout(() => setFeedback(undefined), 700);
  }

  function toggle() {
    const played = deck();
    if (!played) return;
    if (playing()) played.pause();
    else played.play();
  }

  function togglePlaying() {
    show(playing() ? "pause" : "play");
    toggle();
  }

  function seek(seconds: number, play = false) {
    // A lone file's element stops at its end, which a file without a duration does not tell.
    deck()?.seek(Math.max(seconds, 0));
    if (play) deck()?.play();
  }

  function skip(seconds: number) {
    // The deck's own position, since the shown one lags behind keys pressed in a row.
    seek((deck()?.position ?? position()) + seconds);
    show(seconds < 0 ? "backward" : "forward", `${Math.abs(seconds)}초`);
  }

  /** Moves to a track's start, from where the deck is now. */
  function jump(to: (tracks: Track[], seconds: number) => number | undefined) {
    const target = to(props.tracks ?? [], deck()?.position ?? position());
    if (target !== undefined) seek(target);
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

  async function screenshot(save: (png: string, seconds: number) => Promise<void>) {
    const element = deck()?.picture;
    if (!element?.videoWidth) return;
    // At the source's size, whatever size the player shows it at.
    const canvas = document.createElement("canvas");
    canvas.width = element.videoWidth;
    canvas.height = element.videoHeight;
    canvas.getContext("2d")?.drawImage(element, 0, 0);
    const seconds = deck()?.position ?? position();
    const png = new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("no frame"))), "image/png"),
    );
    // Handed over before any wait, while the click still counts for the clipboard.
    const copied = navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
    const saved = png.then(base64).then((data) => save(data, seconds));
    const [copy, file] = await Promise.allSettled([copied, saved]);
    if (file.status === "rejected") toast.error("스크린샷을 저장하지 못했어요.");
    else if (copy.status === "rejected") toast.error("스크린샷을 클립보드에 복사하지 못했어요.");
    else show("capture");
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
    if (!host) return;
    const created = new Deck(host, styles.video, {
      onTime: (seconds) => {
        setPosition(seconds);
        props.onPosition?.(seconds);
      },
      onLength: setFileLength,
      onPlaying: (now) => {
        setPlaying(now);
        props.onPlaying?.(now);
      },
      onError: () => props.onError(),
    });
    setDeck(created);
    props.onControls?.({ seek });
    return () => created.dispose();
  });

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
        <div ref={(element) => (host = element)} class={styles.deck} />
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
                  <Show when={playingAt(props.tracks ?? [], part() * duration())}>
                    {(track) => <span class={styles.hoverSong}>{track().title}</span>}
                  </Show>
                  <span class={styles.hoverTime}>{formatClock(part() * duration())}</span>
                </div>
              )}
            </Show>
            <Show when={sources().length > 0}>
              <div class={styles.sources} aria-hidden="true">
                <For each={sources()}>
                  {(piece) => (
                    <span
                      data-tone={piece.tone}
                      style={{
                        left: `${(piece.start / duration()) * 100}%`,
                        width: `${((piece.end - piece.start) / duration()) * 100}%`,
                      }}
                    />
                  )}
                </For>
              </div>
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
              <Show when={(props.tracks?.length ?? 0) > 0}>
                <span class={styles.roomy}>
                  <IconButton
                    icon="previous"
                    label="이전 곡"
                    shape="player"
                    disabled={previousStart(props.tracks ?? [], position()) === undefined}
                    onClick={() => jump(previousStart)}
                  />
                </span>
              </Show>
              <IconButton
                icon={playing() ? "pause" : "play"}
                label={playing() ? "일시정지" : "재생"}
                keys="K"
                shape="player"
                onClick={toggle}
              />
              <Show when={(props.tracks?.length ?? 0) > 0}>
                <span class={styles.roomy}>
                  <IconButton
                    icon="next"
                    label="다음 곡"
                    shape="player"
                    disabled={nextStart(props.tracks ?? [], position()) === undefined}
                    onClick={() => jump(nextStart)}
                  />
                </span>
              </Show>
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
              <Show when={props.onScreenshot}>
                {(save) => (
                  <IconButton
                    icon="capture"
                    label="스크린샷"
                    shape="player"
                    onClick={() => void screenshot(save())}
                  />
                )}
              </Show>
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

/** The bytes of `blob` as base64. */
function base64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const url = typeof reader.result === "string" ? reader.result : "";
      resolve(url.slice(url.indexOf(",") + 1));
    };
    reader.onerror = () => reject(reader.error ?? new Error("unreadable"));
    reader.readAsDataURL(blob);
  });
}
