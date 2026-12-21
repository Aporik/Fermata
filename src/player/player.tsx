import type { SliderValueChangeReason } from "@ui-sdk/solid/slider";
import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Icon, type IconName } from "../ui/components/icon";
import { Popover, PopoverRadio } from "../ui/components/popover";
import type { CaptionCue } from "../desktop/bindings";
import { captionTrack } from "./transcripts/captions";
import { Slider } from "../ui/components/slider";
import type { Tone } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Deck, type Piece } from "./deck";
import type { Engine, EngineEvents } from "./engine";
import { gapAt, gapsOf, snap, type Gap, type Toward } from "./gaps";
import { KeyboardHelp } from "./keyboard-help";
import { Online, type OnlineMedia } from "./online/online";
import { clampSpeed, formatSpeed, SpeedButton } from "./speed";
import { nextStart, playingAt, previousStart, type Track } from "./tracks";
import styles from "./player.module.css";

// The person's volume carries from one item to the next. In percent.
const [volume, setVolume] = createSignal(100);
const [muted, setMuted] = createSignal(false);
const [captionMode, setCaptionMode] = createSignal<"off" | "original">("off");

/** One bar played across files, such as a live item's broadcast. */
export interface Program {
  /** Seconds of the whole bar. */
  length: number;
  /** Sorted, with gaps where nothing plays. */
  pieces: (Piece & { tone: Tone })[];
}

/** What the player plays. A new value starts playback over. */
export type Media =
  | { kind: "file"; src: string }
  | { kind: "program"; program: Program }
  | { kind: "online"; online: OnlineMedia };

/** What the page around the player works it with. */
export interface PlayerControls {
  /** Seeks, for links such as note timestamps. `play` also starts playback. */
  seek: (seconds: number, play?: boolean) => void;
  pause: () => void;
}

/** The only stretch of the bar that plays, which the controls show from zero. */
export interface Range {
  start: number;
  end: number;
}

/** What Previous or Next does. Without `go` the button is off. */
export interface Step {
  go?: () => void;
  /** On a right click: the video before or after in the queue. */
  video?: () => void;
}

/** A stretch of `pieces` from `range.start` to `range.end`, each piece cut to fit. */
function within(pieces: Piece[], range: Range): Piece[] {
  return pieces.flatMap((piece) => {
    const start = Math.max(piece.start, range.start);
    const end = Math.min(piece.end, range.end);
    if (start >= end) return [];
    const shift = start - piece.start;
    return [
      {
        ...piece,
        start,
        end,
        at: piece.at + shift,
        sound: piece.sound && { ...piece.sound, at: piece.sound.at + shift },
      },
    ];
  });
}

/** A range ends at the first report this close to its end, which the reports may not reach. */
const END_SLACK = 0.05;

/**
 * Plays one file, or a program of several, in the webview's own `<video>`, or a YouTube video
 * online, with its controls and shortcuts.
 */
export function Player(props: {
  media: Media | undefined;
  /** Watch supplies an empty track while no original captions are available. */
  captions?: CaptionCue[];
  /** Seconds where playback starts, as a saved position. */
  start?: number;
  /** Plays only this stretch, and ends at its end. */
  range?: Range;
  /** Songs on the bar, by start. Previous and Next move between them. */
  tracks?: Track[];
  /** What Previous and Next do in place of moving between `tracks`. */
  steps?: { previous: Step; next: Step };
  /** Playback reached the end of the media or of `range`. */
  onEnded?: () => void;
  /** The range's end is a guess, which the time says. */
  estimated?: boolean;
  /** The factor that turns a loud item down, at most 1. Every file of a program shares it. */
  gain?: number;
  onError: () => void;
  /** Keeps a PNG of the picture, given as base64, at `seconds`. Shows the screenshot button. */
  onScreenshot?: (png: string, seconds: number) => Promise<void>;
  /**
   * Seconds into the file, or on the program's bar, as playback moves. `sought` where a seek or
   * a new engine put playback there, not playback running on.
   */
  onPosition?: (seconds: number, sought: boolean) => void;
  /** Seconds of the file or the program, 0 until known. */
  onLength?: (seconds: number) => void;
  onPlaying?: (playing: boolean) => void;
  onControls?: (controls: PlayerControls) => void;
}) {
  const [position, setPosition] = createSignal(0);
  const [fileLength, setFileLength] = createSignal(0);
  const program = () => (props.media?.kind === "program" ? props.media.program : undefined);
  const length = createMemo(() => program()?.length ?? fileLength());
  createEffect(length, (seconds) => {
    props.onLength?.(seconds);
  });
  /** Where the controls start: the range's start, else the bar's. */
  const origin = () => props.range?.start ?? 0;
  /** What the seek bar spans. */
  const duration = createMemo(() =>
    props.range ? Math.max(props.range.end - props.range.start, 0) : length(),
  );
  /** Playing in a window of its own, which the frame stands in for. */
  const [elsewhere, setElsewhere] = createSignal(false);
  const captions = createMemo(() => captionTrack(props.captions, elsewhere()));
  const cue = createMemo(() => captionMode() === "original" && captions()?.(position()));
  const [playing, setPlaying] = createSignal(false);
  /** In percent. */
  const [requestedSpeed, setSpeed] = createSignal(100);
  const [embedSpeed, setEmbedSpeed] = createSignal<number>();
  const speed = () => (elsewhere() ? requestedSpeed() : (embedSpeed() ?? requestedSpeed()));
  const [helpOpen, setHelpOpen] = createSignal(false);
  const [hoverAt, setHoverAt] = createSignal<number>();
  // What a click on the picture or a shortcut just did. The controls show their own changes.
  const [feedback, setFeedback] = createSignal<{ icon: IconName; text?: string }>();
  const [row, setRow] = createSignal<HTMLElement>();
  const [host, setHost] = createSignal<HTMLElement>();
  const [engine, setEngine] = createSignal<Engine>();
  /** The same, for seeks that come from outside any tracking scope, as a page's effects do. */
  let running: Engine | undefined;
  /** What plays, which a new value starts over. A lone file runs to wherever its element ends. */
  const played = createMemo(
    (): { kind: "local"; pieces: Piece[] } | { kind: "online"; online: OnlineMedia } => {
      const media = props.media;
      if (media?.kind === "online") return media;
      const all =
        media?.kind === "program"
          ? media.program.pieces
          : media
            ? [{ start: 0, end: Infinity, picture: media.src, at: 0 }]
            : [];
      return { kind: "local", pieces: props.range ? within(all, props.range) : all };
    },
  );
  /** Where nothing plays, on the bar's seconds. A lone file and an online video have none. */
  const gaps = createMemo((): Gap[] => {
    const media = played();
    const bar = { start: origin(), end: origin() + duration() };
    return media.kind === "local" ? gapsOf(media.pieces, bar) : [];
  });
  /** Seconds on the bar under the pointer. */
  const hovered = () => origin() + (hoverAt() ?? 0) * duration();
  /** The range ended and has not moved since. */
  let ended = false;
  // Colored by source only when more than one plays.
  const sources = createMemo(() => {
    const shown = program()?.pieces ?? [];
    return shown.some((piece) => piece.tone !== shown[0].tone) ? shown : [];
  });
  /** The edge a move into a gap just landed on, which the seek track bumps at. */
  const [bump, setBump] = createSignal<{ at: number; after: boolean }>();
  /** Where the landing the feedback shows now went, so a drag along a gap shows it once. */
  let bounced: number | undefined;
  let player: HTMLElement | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let bumpTimer: ReturnType<typeof setTimeout> | undefined;

  createEffect(
    () => ({ playing: engine(), level: volume(), mute: muted() }),
    ({ playing, level, mute }) => playing?.setVolume(level / 100, mute),
  );
  createEffect(
    () => ({ playing: engine(), rate: requestedSpeed() / 100 }),
    ({ playing, rate }) => playing?.setRate(rate),
  );
  function end() {
    if (ended) return;
    ended = true;
    engine()?.pause();
    props.onEnded?.();
  }

  /** Engines report where a seek lands while it runs. */
  let seeking = false;
  const events: EngineEvents = {
    onTime: (seconds) => {
      setPosition(seconds);
      props.onPosition?.(seconds, seeking);
      if (props.range && seconds >= props.range.end - END_SLACK) end();
    },
    onLength: setFileLength,
    onPlaying: (now) => {
      setPlaying(now);
      props.onPlaying?.(now);
    },
    onEnded: end,
    onError: () => props.onError(),
  };

  // Each medium plays in an engine of its own. The volume and the rate follow below.
  createEffect(
    () => ({ to: host(), media: played(), start: props.start, range: props.range }),
    ({ to, media, start, range }) => {
      if (!to) return;
      setFileLength(0);
      setElsewhere(false);
      setEmbedSpeed(undefined);
      ended = false;
      const from = range ? Math.min(Math.max(start ?? range.start, range.start), range.end) : start;
      setPosition(from ?? 0);
      let created: Engine;
      seeking = true;
      if (media.kind === "online") {
        created = new Online(to, styles.frame, media.online, from ?? 0, {
          ...events,
          onElsewhere: setElsewhere,
          onRate: (rate) => setEmbedSpeed(Math.round(rate * 100)),
        });
      } else {
        const local = new Deck(to, styles.video, events);
        local.load(media.pieces, from);
        created = local;
        // A range where no file plays, such as a gap in a broadcast, cannot play at all.
        if (range && media.pieces.length === 0) props.onError();
      }
      seeking = false;
      running = created;
      setEngine(created);
      return () => {
        if (running === created) running = undefined;
        created.dispose();
      };
    },
  );
  createEffect(
    () => ({ playing: engine(), gain: props.gain ?? 1 }),
    ({ playing, gain }) => playing?.setGain?.(gain),
  );

  function show(icon: IconName, text?: string) {
    clearTimeout(timer);
    bounced = undefined;
    setFeedback({ icon, text });
    timer = setTimeout(() => {
      bounced = undefined;
      setFeedback(undefined);
    }, 700);
  }

  /** Shows that a move aimed at `target`, where nothing plays, landed at `landed` instead. */
  function bounce(target: number, landed: number) {
    if (landed === bounced) return;
    const after = landed > target;
    show(after ? "edgeAfter" : "edgeBefore", formatClock(Math.max(landed - origin(), 0)));
    bounced = landed;
    clearTimeout(bumpTimer);
    setBump({ at: landed, after });
    bumpTimer = setTimeout(() => setBump(undefined), 200);
  }

  function toggle() {
    const current = engine();
    if (!current) return;
    if (playing()) return current.pause();
    // An ended range plays again from its start.
    if (ended && props.range) return seek(props.range.start, true);
    current.play();
  }

  function togglePlaying() {
    show(playing() ? "pause" : "play");
    toggle();
  }

  /** Seconds on the bar, kept inside the range. */
  function inside(seconds: number) {
    const range = props.range;
    return range
      ? Math.min(Math.max(seconds, range.start), Math.max(range.end - END_SLACK * 2, range.start))
      : Math.max(seconds, 0);
  }

  function seek(seconds: number, play = false) {
    ended = false;
    // A lone file's element stops at its end, which a file without a duration does not tell.
    seeking = true;
    try {
      running?.seek(inside(seconds));
    } finally {
      seeking = false;
    }
    if (play) running?.play();
  }

  /**
   * Seeks where the person moved, or beside the gap the target falls in, as `toward` picks.
   * Returns whether it landed beside a gap.
   */
  function move(seconds: number, toward: Toward): boolean {
    const target = inside(seconds);
    const landed = snap(gaps(), target, toward);
    if (landed === undefined) {
      seek(target);
      return false;
    }
    bounce(target, landed);
    seek(landed);
    return true;
  }

  /** The engine's own position, since the shown one lags behind keys pressed in a row. */
  const now = () => engine()?.position ?? position();

  function skip(seconds: number) {
    if (!move(now() + seconds, seconds < 0 ? "back" : "forward"))
      show(seconds < 0 ? "backward" : "forward", `${Math.abs(seconds)}초`);
  }

  /** Moves to a track's start, from where the engine is now, or to where its sound begins. */
  function jump(to: (tracks: Track[], seconds: number) => number | undefined) {
    const target = to(props.tracks ?? [], now());
    if (target !== undefined) move(target, "forward");
  }

  /** A pointer lands beside a gap on its nearer edge, and a key on the side it moves to. */
  function slide(seconds: number, reason: SliderValueChangeReason) {
    if (!duration()) return;
    const target = origin() + seconds;
    const pointer = reason === "drag" || reason === "track-press";
    // Against the value the key stepped from.
    move(target, pointer ? "nearest" : target < position() ? "back" : "forward");
  }

  const stepping = () => props.steps !== undefined || (props.tracks?.length ?? 0) > 0;
  const previous = createMemo(
    (): Step =>
      props.steps?.previous ?? {
        go:
          previousStart(props.tracks ?? [], position()) === undefined
            ? undefined
            : () => jump(previousStart),
      },
  );
  const next = createMemo(
    (): Step =>
      props.steps?.next ?? {
        go:
          nextStart(props.tracks ?? [], position()) === undefined
            ? undefined
            : () => jump(nextStart),
      },
  );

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
    show("speed");
  }

  async function screenshot(save: (png: string, seconds: number) => Promise<void>) {
    const element = engine()?.picture;
    if (!element?.videoWidth) return;
    // At the source's size, whatever size the player shows it at.
    const canvas = document.createElement("canvas");
    canvas.width = element.videoWidth;
    canvas.height = element.videoHeight;
    canvas.getContext("2d")?.drawImage(element, 0, 0);
    const seconds = engine()?.position ?? position();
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
    props.onControls?.({ seek, pause: () => running?.pause() });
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
      clearTimeout(bumpTimer);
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
        <div ref={setHost} class={styles.deck} />
        <Show when={elsewhere()}>
          <div class={styles.elsewhere} role="status">
            <Icon name="youtube" size={28} />
            YouTube 창에서 재생 중
          </div>
        </Show>
        {/* The play button does the same for the keyboard. */}
        <div class={styles.surface} onClick={togglePlaying} onDblClick={toggleFullscreen} />
        <Show when={cue()}>
          {(text) => (
            <div class={styles.captions}>
              <span>{text()}</span>
            </div>
          )}
        </Show>
        <Show when={feedback()} keyed>
          {(shown) => (
            <p class={styles.feedback} role="status">
              <Icon name={shown.icon} size={26} />
              {shown.icon === "speed" ? formatSpeed(speed()) : shown.text}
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
            <Show when={duration() > 0 && hoverAt() !== undefined}>
              <div class={styles.hover} style={{ "--at": hoverAt() }} aria-hidden="true">
                <Show when={playingAt(props.tracks ?? [], hovered())}>
                  {(track) => <span class={styles.hoverSong}>{track().title}</span>}
                </Show>
                <span class={styles.hoverTime}>
                  <Show
                    when={gapAt(gaps(), hovered())}
                    keyed
                    fallback={formatClock(hovered() - origin())}
                  >
                    {(gap) =>
                      `${formatClock(gap.start - origin())} – ${formatClock(gap.end - origin())}`
                    }
                  </Show>
                </span>
              </div>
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
              value={Math.max(position() - origin(), 0)}
              max={duration()}
              format={(value) => `${formatClock(value)} / ${formatClock(duration())}`}
              onChange={slide}
              marks={
                <div class={styles.gaps} aria-hidden="true">
                  <For each={gaps()}>
                    {(gap) => (
                      <span
                        class={styles.gap}
                        style={{
                          left: `${((gap.start - origin()) / duration()) * 100}%`,
                          width: `${((gap.end - gap.start) / duration()) * 100}%`,
                        }}
                      />
                    )}
                  </For>
                  <Show when={bump()} keyed>
                    {(shown) => (
                      <span
                        class={styles.bump}
                        data-after={shown.after ? "" : undefined}
                        style={{ left: `${((shown.at - origin()) / duration()) * 100}%` }}
                      />
                    )}
                  </Show>
                </div>
              }
            />
          </div>
          <div class={styles.row} ref={setRow} data-cc={props.captions ? "" : undefined}>
            <div class={styles.group}>
              <Show when={stepping()}>
                <StepButton
                  icon="previous"
                  label="이전 곡"
                  videoLabel="이전 영상"
                  step={previous()}
                />
              </Show>
              <IconButton
                icon={playing() ? "pause" : "play"}
                label={playing() ? "일시정지" : "재생"}
                keys="K"
                shape="player"
                onClick={toggle}
              />
              <Show when={stepping()}>
                <StepButton icon="next" label="다음 곡" videoLabel="다음 영상" step={next()} />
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
              {formatClock(Math.max(position() - origin(), 0))}{" "}
              <span>/ {formatClock(duration())}</span>
              <Show when={props.estimated}>
                <span title="곡 길이를 추정했어요"> 추정</span>
              </Show>
              <Show when={speed() !== 100}>
                <span>· {formatSpeed(speed())}</span>
              </Show>
            </p>
            <div class={[styles.group, styles.end]}>
              <Show when={props.media?.kind !== "online" && props.onScreenshot}>
                {(save) => (
                  <IconButton
                    icon="capture"
                    label="스크린샷"
                    shape="player"
                    onClick={() => void screenshot(save())}
                  />
                )}
              </Show>
              <Show when={props.captions}>
                <Show
                  when={captions()}
                  fallback={<IconButton icon="languages" label="자막" shape="player" disabled />}
                >
                  <CaptionButton anchor={row()} />
                </Show>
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

function CaptionButton(props: { anchor?: Element }) {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      open={open()}
      onOpenChange={setOpen}
      title="자막"
      titleLook="hidden"
      side="top"
      align="end"
      anchor={props.anchor}
      sideOffset={30}
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          icon={captionMode() === "original" ? "captions" : "languages"}
          label="자막"
          shape="player"
        />
      )}
    >
      <PopoverRadio
        label="자막"
        value={captionMode()}
        options={[
          { value: "off", label: "끄기" },
          { value: "original", label: "원문" },
        ]}
        onChange={(mode) => {
          setCaptionMode(mode);
          setOpen(false);
        }}
      />
    </Popover>
  );
}

/** Previous or Next, which a right click moves a video in the queue with. */
function StepButton(props: { icon: IconName; label: string; videoLabel: string; step: Step }) {
  return (
    <span
      class={styles.roomy}
      onContextMenu={(event) => {
        const video = props.step.video;
        if (!video) return;
        event.preventDefault();
        video();
      }}
    >
      <IconButton
        icon={props.icon}
        label={props.step.video ? `${props.label} · 우클릭은 ${props.videoLabel}` : props.label}
        shape="player"
        disabled={!props.step.go}
        onClick={() => props.step.go?.()}
      />
    </span>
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
