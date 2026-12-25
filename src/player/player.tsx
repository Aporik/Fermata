import type { SliderValueChangeReason } from "@ui-sdk/solid/slider";
import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, For, onSettled, Show, useContext } from "solid-js";
import { IconButton } from "../ui/components/button";
import { Icon, type IconName } from "../ui/components/icon";
import { captionTrack, type Captions } from "./transcripts/captions";
import { troubleOf } from "./translation/status";
import { isKorean, TranslationContext } from "./translation/translation";
import { Slider } from "../ui/components/slider";
import type { Tone } from "../ui/components/status";
import { createFullscreenToggle } from "../ui/layout/fullscreen";
import { formatClock } from "../ui/format";
import { Deck, pictureAt, type Piece } from "./deck";
import { activityPath } from "./activity";
import type { Engine, EngineEvents, PictureSize } from "./engine";
import { gapAt, gapsOf, snap, type Gap, type Toward } from "./gaps";
import type { Glow } from "./glow";
import { closedToTray, pauseWhenHidden } from "./hidden";
import { KeyboardHelp } from "./keyboard-help";
import { Online, type OnlineMedia } from "./online/online";
import { keptMask } from "../ui/components/holes";
import { Scenes } from "./scenes";
import { takeScreenshot } from "./screenshot";
import { captionLanguages, SettingsButton, type Choice } from "./settings";
import { clampSpeed, formatSpeed } from "./speed";
import type { StillHandOff } from "./still";
import { nextStart, playingAt, previousStart, type Track } from "./tracks";
import { setVolume, sound, toggleMuted as toggleSound } from "./volume";
import styles from "./player.module.css";

const volume = () => sound().volume;
const muted = () => sound().muted;

/** Playback stands still this long before it says so, since a short stop would only flicker. */
const STALL_MS = 400;
/** The pointer rests this long before it and the controls hide. */
const IDLE_MS = 2500;
/** The slider also ends a drag when the window loses the focus or the release went unseen. */
const DRAG_ENDS = ["pointerup", "pointercancel", "lostpointercapture", "blur"] as const;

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

export interface Steps {
  previous: Step;
  next: Step;
  /** What they step by, songs by default. */
  unit?: string;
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
  captions?: Captions;
  /** Seconds where playback starts, as a saved position. */
  start?: number;
  /** Shows the picture at `start` and waits for Play. Read as the media loads. */
  paused?: boolean;
  /** Plays only this stretch, and ends at its end. */
  range?: Range;
  /** Songs on the bar, by start. Previous and Next move between them. */
  tracks?: Track[];
  /** How much chat each equal part of the bar has, from 0 to 1, drawn above it outside its gaps. */
  activity?: readonly number[];
  /** Takes its light from a saved file's picture. */
  glow?: Glow;
  /** Shows the last picture of the player before until this one has its own. */
  stills?: StillHandOff;
  /** The panel beside the player, which the `T` key and a button open and close. */
  panel?: { open: boolean; label: string; toggle: () => void };
  /** One of a feed, whose page handles Up and Down in place of the volume. */
  feed?: boolean;
  /** The page has notes, whose shortcut the list of shortcuts then shows. */
  notes?: boolean;
  /** Goes to fullscreen and back with more than the player. */
  onFullscreen?: () => void;
  /** The size of the picture shown, or `undefined` where nothing tells it. */
  onPicture?: (size: PictureSize | undefined) => void;
  /** What Previous and Next do in place of moving between `tracks`. */
  steps?: Steps;
  /** The videos beside this one in the list that Watch plays. */
  videos?: { previous?: () => void; next?: () => void };
  /** Whether Watch goes on through a channel's or a search's list, which the settings switch. */
  autoplay?: Choice;
  /** Whether a saved file's picture lights the page around it, which the settings switch. */
  light?: Choice;
  /** Playback reached the end of the media or of `range`. */
  onEnded?: () => void;
  /** The range's end is a guess, which the time says. */
  estimated?: boolean;
  /** The factor that turns a loud item down, at most 1. Every file of a program shares it. */
  gain?: number;
  onError: () => void;
  /**
   * Keeps a PNG of the picture at `seconds`. Called as the frame is taken, before the PNG is
   * ready. Shows the screenshot button, whose key is `S`.
   */
  onScreenshot?: (png: Promise<Blob>, seconds: number) => Promise<void>;
  /** Seconds into the file, or on the program's bar, as playback moves. */
  onPosition?: (seconds: number) => void;
  /** Seconds of the file or the program, 0 until known. */
  onLength?: (seconds: number) => void;
  onPlaying?: (playing: boolean) => void;
  onControls?: (controls: PlayerControls) => void;
}) {
  const [position, setPosition] = createSignal(0);
  const [fileLength, setFileLength] = createSignal(0);
  const program = () => (props.media?.kind === "program" ? props.media.program : undefined);
  /** Whether the online video airs, once its embed contradicts the media. */
  const [airs, setAirs] = createSignal<boolean>();
  /** A broadcast at its live edge, which has no bar to move along and no other speed. */
  const live = () => props.media?.kind === "online" && (airs() ?? props.media.online.live === true);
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
  const translation = useContext(TranslationContext);
  const lines = createMemo(
    () => {
      const mode = translation.captionMode();
      return mode === "off" ? undefined : captions()?.(position(), mode);
    },
    {
      equals: (a, b) =>
        a?.original === b?.original && a?.korean === b?.korean && a?.room === b?.room,
    },
  );
  /** Why Korean captions do not come now, which the CC button says. */
  const trouble = createMemo(() =>
    isKorean(translation.captionMode()) ? troubleOf(translation.state()) : undefined,
  );
  /** The list that Korean is wanted for, while its captions show here. */
  const translated = createMemo(() =>
    isKorean(translation.captionMode()) && captions() ? props.captions?.revision : undefined,
  );
  const second = createMemo(() => Math.floor(position()));
  createEffect(
    () => {
      const revision = translated();
      return revision === undefined ? undefined : { revision, at: second() };
    },
    (wanted) => {
      if (wanted) void translation.source().wantCaptions(wanted);
    },
  );
  createEffect(
    () => translated() !== undefined,
    (wants) => {
      if (wants) return () => void translation.source().wantCaptions(null);
    },
  );
  const [playing, setPlaying] = createSignal(false);
  /** In percent. */
  const [requestedSpeed, setSpeed] = createSignal(100);
  const [embedSpeed, setEmbedSpeed] = createSignal<number>();
  const speed = () => (elsewhere() ? requestedSpeed() : (embedSpeed() ?? requestedSpeed()));
  const [helpOpen, setHelpOpen] = createSignal(false);
  const [hoverAt, setHoverAt] = createSignal<number>();
  /**
   * What a click on the picture or a shortcut just did. The controls show their own changes.
   * `again` where it follows another that still showed, which it replaces in place.
   */
  const [feedback, setFeedback] = createSignal<{ icon: IconName; text?: string; again: boolean }>();
  /** Seconds that skips in a row moved so far, back below zero, while their answer shows. */
  let skipped = 0;
  const [row, setRow] = createSignal<HTMLElement>();
  const [host, setHost] = createSignal<HTMLElement>();
  const [engine, setEngine] = createSignal<Engine>();
  pauseWhenHidden(() => engine()?.pause());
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
  /** The gaps on the seek track, from its start. */
  const holes = createMemo(() =>
    gaps().map((gap) => ({ start: gap.start - origin(), end: gap.end - origin() })),
  );
  const [stalled, setStalled] = createSignal(false);
  const [buffering, setBuffering] = createSignal(false);
  createEffect(stalled, (still) => {
    if (!still) return;
    const wait = setTimeout(() => setBuffering(true), STALL_MS);
    return () => {
      clearTimeout(wait);
      setBuffering(false);
    };
  });
  const [idle, setIdle] = createSignal(false);
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  /** Shows the pointer and the controls until the pointer rests again. */
  function wake() {
    clearTimeout(idleTimer);
    setIdle(false);
    idleTimer = setTimeout(() => setIdle(true), IDLE_MS);
  }
  /** Where a drag along the seek bar holds playback. */
  let dragged: number | undefined;
  /** Seconds on the bar under the pointer. */
  const hovered = () => origin() + (hoverAt() ?? 0) * duration();
  /** The scene under the pointer, above the seek bar. */
  const scenes = new Scenes();
  /** Shows what a pointer at `part` of the seek bar points at, which a drag shows by itself. */
  function hover(part: number | undefined) {
    setHoverAt(part);
    const media = played();
    const place =
      part !== undefined && media.kind === "local"
        ? // The bar's end shows the last frame.
          pictureAt(media.pieces, origin() + Math.min(part * duration(), duration() - 0.1))
        : undefined;
    scenes.look(place, dragged !== undefined);
  }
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

  /** The element whose picture shows, once its size is known. */
  const [picture, setPicture] = createSignal<HTMLVideoElement>();
  createEffect(
    () => ({ glow: props.glow, shown: picture() }),
    ({ glow, shown }) => glow?.follow(shown),
  );
  createEffect(
    () => props.glow,
    (glow) => {
      if (glow) player?.prepend(glow.bars);
      return () => glow?.follow(undefined);
    },
  );

  const events: EngineEvents = {
    onTime: (seconds) => {
      // The drag tells where it is itself, ahead of the picture.
      if (dragged !== undefined) return;
      setPosition(seconds);
      props.onPosition?.(seconds);
      if (props.range && seconds >= props.range.end - END_SLACK) end();
    },
    onLength: setFileLength,
    onWaiting: setStalled,
    onScrubbed: (picture, seconds) => scenes.take(picture, seconds),
    onPicture: (shown) => {
      setPicture(shown);
      props.onPicture?.(shown && { width: shown.videoWidth, height: shown.videoHeight });
    },
    onPlaying: (now) => {
      // An ended file starts over on Play, and ends again.
      if (now && !props.range) ended = false;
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
      setAirs(undefined);
      setStalled(false);
      ended = false;
      dragged = undefined;
      const from = range ? Math.min(Math.max(start ?? range.start, range.start), range.end) : start;
      setPosition(from ?? 0);
      let created: Engine;
      if (media.kind === "online") {
        props.onPicture?.(undefined);
        created = new Online(
          to,
          styles.frame,
          media.online,
          from ?? 0,
          {
            ...events,
            onElsewhere: setElsewhere,
            onRate: (rate) => setEmbedSpeed(Math.round(rate * 100)),
            onLive: setAirs,
          },
          { held: range !== undefined },
        );
        if (closedToTray()) created.pause();
      } else {
        const local = new Deck(to, styles.video, events, props.stills?.take());
        local.load(media.pieces, from, props.paused || closedToTray());
        created = local;
        // A range where no file plays, such as a gap in a broadcast, cannot play at all.
        if (range && media.pieces.length === 0) props.onError();
      }
      running = created;
      setEngine(created);
      return () => {
        if (running === created) running = undefined;
        if (created instanceof Deck) props.stills?.leave(created.still());
        created.dispose();
        scenes.close();
        setPicture(undefined);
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
    skipped = 0;
    setFeedback((before) => ({ icon, text, again: before !== undefined }));
    timer = setTimeout(() => {
      bounced = undefined;
      skipped = 0;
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
    dragged = undefined;
    // A lone file's element stops at its end, which a file without a duration does not tell.
    running?.seek(inside(seconds));
    if (play) running?.play();
  }

  /**
   * Seeks where the person moved, or beside the gap the target falls in, as `toward` picks.
   * Returns whether it landed beside a gap.
   */
  function move(seconds: number, toward: Toward, go = seek): boolean {
    const target = inside(seconds);
    const landed = snap(gaps(), target, toward);
    if (landed === undefined) {
      go(target);
      return false;
    }
    bounce(target, landed);
    go(landed);
    return true;
  }

  /** Holds playback at `seconds` while the pointer is down on the seek bar. */
  function drag(seconds: number) {
    if (dragged === undefined) for (const type of DRAG_ENDS) addEventListener(type, letGo);
    dragged = seconds;
    ended = false;
    running?.scrub?.(seconds);
    setPosition(seconds);
    props.onPosition?.(seconds);
  }

  /** Goes on from where the drag ended, as it played before. */
  function letGo() {
    for (const type of DRAG_ENDS) removeEventListener(type, letGo);
    leaveSlider();
    if (dragged === undefined) return;
    seek(dragged);
    hover(hoverAt());
  }

  /** A slider takes the focus on its own when pressed. */
  function leaveSlider() {
    const slider = document.activeElement;
    if (!(slider instanceof HTMLInputElement) || !player?.contains(slider)) return;
    // One in the settings keeps the focus, but the player may be in a dialog itself.
    if (slider.closest("[popover]")?.contains(player) !== false) slider.blur();
  }

  /** The engine's own position, since the shown one lags behind keys pressed in a row. */
  const now = () => engine()?.position ?? position();

  /** Skips in a row the same way add up in what shows, as `10초`, `20초` and on. */
  function skip(seconds: number) {
    if (move(now() + seconds, seconds < 0 ? "back" : "forward")) return;
    const total = skipped * seconds > 0 ? skipped + seconds : seconds;
    show(seconds < 0 ? "backward" : "forward", `${Math.abs(total)}초`);
    skipped = total;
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
    if (pointer) move(target, "nearest", drag);
    // Against the value the key stepped from.
    else move(target, target < position() ? "back" : "forward");
  }

  /** Previous and Next move between songs, not between videos. */
  const bySong = () => props.steps !== undefined || (props.tracks?.length ?? 0) > 0;
  /** What they step by: the songs of a queue, the ranges of a video's bar, or videos. */
  const unit = () => (props.steps ? (props.steps.unit ?? "곡") : bySong() ? "구간" : "영상");
  const stepping = () => bySong() || props.videos !== undefined;
  const previous = createMemo(
    (): Step =>
      props.steps?.previous ?? {
        video: bySong() ? props.videos?.previous : undefined,
        go: !bySong()
          ? props.videos?.previous
          : previousStart(props.tracks ?? [], position()) === undefined
            ? undefined
            : () => jump(previousStart),
      },
  );
  const next = createMemo(
    (): Step =>
      props.steps?.next ?? {
        video: bySong() ? props.videos?.next : undefined,
        go: !bySong()
          ? props.videos?.next
          : nextStart(props.tracks ?? [], position()) === undefined
            ? undefined
            : () => jump(nextStart),
      },
  );

  function changeVolume(step: number) {
    const next = Math.min(Math.max((muted() ? 0 : volume()) + step, 0), 100);
    setVolume(next);
    show(next === 0 ? "muted" : "volume", `${next}%`);
  }

  function toggleMuted() {
    show(muted() ? "volume" : "muted");
    toggleSound();
  }

  function toggleCaptions() {
    if (!captions()) return show("languages", "자막 없음");
    const mode = translation.toggleCaptions();
    if (mode === "off") show("languages", "자막 끔");
    else show("captions", captionLanguages.find(({ value }) => value === mode)?.label);
  }

  function changeSpeed(step: number) {
    const next = clampSpeed(speed() + step);
    setSpeed(next);
    show("speed");
  }

  async function screenshot() {
    const current = engine();
    if (!current || !props.onScreenshot) return;
    const taken = await takeScreenshot(current, props.onScreenshot);
    if (taken === "notSaved") toast.error("스크린샷을 저장하지 못했어요.");
    else if (taken === "notCopied") toast.error("스크린샷을 클립보드에 복사하지 못했어요.");
    else if (taken === "done") show("capture");
  }

  const changeFullscreen = createFullscreenToggle();
  function toggleFullscreen() {
    if (props.onFullscreen) return props.onFullscreen();
    if (player) void changeFullscreen(player);
  }

  // Keys count by their place, so they also work while the keyboard writes Korean.
  const shortcuts: Record<string, () => void> = {
    KeyK: togglePlaying,
    Space: togglePlaying,
    ArrowUp: () => changeVolume(5),
    ArrowDown: () => changeVolume(-5),
    KeyM: toggleMuted,
    KeyC: toggleCaptions,
    KeyF: toggleFullscreen,
    KeyS: screenshot,
    KeyT: () => props.panel?.toggle(),
    "Shift+Slash": () => setHelpOpen(true),
  };
  /** These need a bar to move along. */
  const moves: Record<string, () => void> = {
    ArrowLeft: () => skip(-5),
    ArrowRight: () => skip(5),
    KeyJ: () => skip(-10),
    KeyL: () => skip(10),
    "Shift+Comma": () => changeSpeed(-25),
    "Shift+Period": () => changeSpeed(25),
  };

  onSettled(() => {
    props.onControls?.({ seek });
  });

  onSettled(() => {
    const press = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      if (!(event.target instanceof Element)) return;
      const target = event.target;
      const holder = target.closest(
        "input, textarea, dialog, [role='dialog'], [role='menu'], [popover]",
      );
      // The dialog that the player itself is in leaves it the keys.
      if (holder && !(player && holder.contains(player))) return;
      // A focused control keeps the keys that work it.
      if (event.code === "Space" && target.closest("button, a, [role='tab']")) return;
      if (event.code.startsWith("Arrow") && target.closest("[role='slider']")) return;
      const key = (event.shiftKey ? "Shift+" : "") + event.code;
      const run = shortcuts[key] ?? (live() ? undefined : moves[key]);
      if (!run) return;
      event.preventDefault();
      // Held, they would fade the screen or save a file again and again.
      if (event.repeat && (run === toggleFullscreen || run === screenshot)) return;
      run();
      wake();
    };
    wake();
    addEventListener("keydown", press);
    return () => {
      clearTimeout(timer);
      clearTimeout(bumpTimer);
      clearTimeout(idleTimer);
      dragged = undefined;
      letGo();
      removeEventListener("keydown", press);
    };
  });

  return (
    <>
      <section
        ref={(element) => (player = element)}
        class={styles.player}
        data-idle={playing() && idle() ? "" : undefined}
        data-feed={props.feed ? "" : undefined}
        onPointerMove={wake}
        onPointerDown={wake}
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
        <Show when={lines()?.original || lines()?.korean}>
          <div
            class={styles.captions}
            data-both={translation.captionMode() === "both" ? "" : undefined}
          >
            <Show when={lines()?.original}>
              {(text) => (
                <p class={styles.original}>
                  <span>{text()}</span>
                </p>
              )}
            </Show>
            <Show when={lines()?.korean || lines()?.room}>
              <p lang="ko" class={styles.korean}>
                <span>{lines()?.korean}</span>
              </p>
            </Show>
          </div>
        </Show>
        <Show when={buffering() && !feedback()}>
          <p class={styles.disc} role="status" aria-label="불러오는 중">
            <Icon name="loading" size="var(--flash)" />
          </p>
        </Show>
        <Show when={feedback()} keyed>
          {(shown) => (
            <p
              class={styles.feedback}
              role="status"
              data-again={shown.again ? "" : undefined}
              data-words={shown.text || shown.icon === "speed" ? "" : undefined}
            >
              <Icon name={shown.icon} size="var(--flash)" />
              <Show when={shown.icon === "speed" ? formatSpeed(speed()) : shown.text}>
                {(text) => <span>{text()}</span>}
              </Show>
            </p>
          )}
        </Show>
        {/* A press leaves no focus behind, or the shortcuts would work the pressed control. */}
        <div
          class={styles.controls}
          onMouseDown={(event) => event.preventDefault()}
          onPointerUp={leaveSlider}
        >
          <Show when={!live()} fallback={<div class={styles.edge} aria-hidden="true" />}>
            <div
              class={styles.seek}
              onPointerMove={(event) => {
                const bar = event.currentTarget.getBoundingClientRect();
                const part = Math.min(Math.max((event.clientX - bar.left) / bar.width, 0), 1);
                hover(part);
              }}
              onPointerLeave={() => hover(undefined)}
            >
              <Show when={duration() > 0 && hoverAt() !== undefined}>
                <div class={styles.hover} style={{ "--at": hoverAt() }} aria-hidden="true">
                  {scenes.canvas}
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
              <Show when={props.activity}>
                {(parts) => (
                  <svg
                    class={styles.activity}
                    style={{
                      "mask-image": holes().length ? keptMask(holes(), 0, duration()) : undefined,
                    }}
                    viewBox={`0 0 ${parts().length} 1`}
                    preserveAspectRatio="none"
                    aria-hidden="true"
                  >
                    <path d={activityPath(parts())} />
                  </svg>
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
                value={Math.max(position() - origin(), 0)}
                max={duration()}
                format={(value) => `${formatClock(value)} / ${formatClock(duration())}`}
                onChange={slide}
                holes={holes()}
                marks={
                  <div class={styles.gaps} aria-hidden="true">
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
          </Show>
          <div class={styles.row} ref={setRow} data-cc={props.captions ? "" : undefined}>
            <div class={styles.group}>
              <Show when={stepping()}>
                <StepButton
                  icon="previous"
                  label={`이전 ${unit()}`}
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
                <StepButton
                  icon="next"
                  label={`다음 ${unit()}`}
                  videoLabel="다음 영상"
                  step={next()}
                />
              </Show>
            </div>
            <div class={[styles.group, styles.volume]}>
              <IconButton
                icon={muted() || volume() === 0 ? "muted" : "volume"}
                label={muted() ? "음소거 해제" : "음소거"}
                keys="M"
                shape="player"
                onClick={toggleSound}
              />
              <div class={styles.level}>
                <Slider
                  kind="volume"
                  label="음량"
                  value={muted() ? 0 : volume()}
                  max={100}
                  format={(value) => `${value}%`}
                  onChange={setVolume}
                />
              </div>
            </div>
            <Show
              when={!live()}
              fallback={
                <p
                  class={[styles.group, styles.time, styles.onAir]}
                  data-paused={playing() ? undefined : ""}
                >
                  라이브
                </p>
              }
            >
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
            </Show>
            <div class={[styles.group, styles.end]}>
              <Show when={props.onScreenshot}>
                <IconButton
                  icon="capture"
                  label="스크린샷"
                  keys="S"
                  shape="player"
                  onClick={() => void screenshot()}
                />
              </Show>
              <Show when={captions()}>
                <IconButton
                  icon={
                    trouble()?.icon ??
                    (translation.captionMode() === "off" ? "languages" : "captions")
                  }
                  label={translation.captionMode() === "off" ? "자막 켜기" : "자막 끄기"}
                  hint={trouble()?.label}
                  keys="C"
                  shape="player"
                  aria-pressed={translation.captionMode() === "off" ? "false" : "true"}
                  onClick={() => translation.toggleCaptions()}
                />
              </Show>
              <SettingsButton
                anchor={row()}
                light={props.media?.kind === "online" ? undefined : props.light}
                autoplay={props.autoplay}
                captions={captions() !== undefined}
                speed={live() ? undefined : { value: speed(), set: setSpeed }}
              />
              <Show when={props.panel}>
                {(panel) => (
                  <IconButton
                    icon="panelRight"
                    label={`${panel().label} ${panel().open ? "숨기기" : "보기"}`}
                    keys="T"
                    shape="player"
                    onClick={() => panel().toggle()}
                  />
                )}
              </Show>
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
      <KeyboardHelp
        open={helpOpen()}
        notes={props.notes ?? false}
        feed={props.feed ?? false}
        onOpenChange={setHelpOpen}
      />
    </>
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
        label={props.label}
        hint={props.step.video ? `L: ${props.label}, R: ${props.videoLabel}` : undefined}
        shape="player"
        disabled={!props.step.go}
        onClick={() => props.step.go?.()}
      />
    </span>
  );
}
