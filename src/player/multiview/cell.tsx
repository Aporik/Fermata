import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  Loading,
  onSettled,
  Show,
} from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { Slider } from "../../ui/components/slider";
import { formatClock } from "../../ui/format";
import type { PlayerSource } from "../source";
import type { Entry } from "./multiview";
import styles from "./multiview-screen.module.css";

/** One item on the stage, which plays its representative version on its own. */
export function Cell(props: {
  entry: Entry;
  source: PlayerSource;
  loud: boolean;
  onToggleSound: () => void;
  onRemove: () => void;
  /** Hands out the video while it is on the page, so the toolbar can play every cell. */
  onVideo: (video: HTMLVideoElement | undefined) => void;
  onPlaying: (playing: boolean) => void;
}) {
  /** Counts the loads, so a new one reads the item again and starts a new video. */
  const [load, setLoad] = createSignal(1);
  const playable = createMemo(() => {
    load();
    return props.source.playable(props.entry.id);
  });
  /** Where the video was, which the next load goes on from. */
  let reached = 0;
  const [volume, setVolume] = createSignal(100);
  const [problem, setProblem] = createSignal<string>();
  return (
    <section class={styles.card} aria-label={props.entry.title}>
      <header class={styles.bar}>
        <IconButton
          icon={props.loud ? "volume" : "muted"}
          label={props.loud ? "소리 끄기" : "소리 켜기"}
          size="sm"
          onClick={() => props.onToggleSound()}
        />
        <IconButton
          icon="refresh"
          label="새로고침"
          size="sm"
          onClick={() => {
            setProblem(undefined);
            setLoad((count) => count + 1);
          }}
        />
        <IconButton
          icon="close"
          label="멀티뷰에서 빼기"
          size="sm"
          onClick={() => props.onRemove()}
        />
      </header>
      <Errored fallback={(error) => <Notice text={String(error())} />}>
        <Loading fallback={<div class={styles.screen} />}>
          <Show when={playable().version} fallback={<Notice text="저장된 파일이 없어요." />}>
            {(version) => (
              <Show
                when={playable().seekable}
                fallback={
                  <Notice text={problem() ?? "앱에서 정확히 이동할 수 없는 파일이에요."}>
                    <Button
                      size="sm"
                      icon="play"
                      onClick={() =>
                        props.source
                          .open(props.entry.id)
                          .catch((error) => setProblem(String(error)))
                      }
                    >
                      기본 플레이어로 열기
                    </Button>
                  </Notice>
                }
              >
                <Show when={load()} keyed>
                  {(_load) => (
                    <Screen
                      src={props.source.mediaUrl(props.entry.id, version())}
                      title={props.entry.title}
                      muted={!props.loud}
                      start={reached}
                      onPosition={(seconds) => (reached = seconds)}
                      volume={volume()}
                      onVolume={setVolume}
                      onToggleSound={props.onToggleSound}
                      onVideo={props.onVideo}
                      onPlaying={props.onPlaying}
                    />
                  )}
                </Show>
              </Show>
            )}
          </Show>
        </Loading>
      </Errored>
    </section>
  );
}

function Notice(props: { text: string; children?: JSX.Element }) {
  return (
    <div class={[styles.screen, styles.notice]} role="status">
      <Icon name="warning" size={20} />
      <p>{props.text}</p>
      {props.children}
    </div>
  );
}

/** The parts of the player that a cell has room for. Keys stay with the watch page. */
function Screen(props: {
  src: string;
  title: string;
  muted: boolean;
  /** Where it starts, in seconds. */
  start: number;
  onPosition: (seconds: number) => void;
  /** In percent, for this cell alone. */
  volume: number;
  onVolume: (level: number) => void;
  onToggleSound: () => void;
  onVideo: (video: HTMLVideoElement | undefined) => void;
  onPlaying: (playing: boolean) => void;
}) {
  const [video, setVideo] = createSignal<HTMLVideoElement>();
  const [position, setPosition] = createSignal(0);
  const [duration, setDuration] = createSignal(0);
  const [playing, setPlaying] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  let started = false;
  createEffect(
    () => ({ element: video(), level: props.volume, mute: props.muted }),
    ({ element, level, mute }) => {
      if (!element) return;
      element.volume = level / 100;
      element.muted = mute;
      // Starts only once its sound is set, so a muted cell never makes a sound.
      if (started) return;
      started = true;
      void element.play().catch(() => undefined);
    },
  );
  onSettled(() => {
    props.onVideo(video());
    return () => props.onVideo(undefined);
  });

  function report(on: boolean) {
    setPlaying(on);
    props.onPlaying(on);
  }

  function toggle() {
    const element = video();
    if (!element) return;
    if (element.paused) void element.play().catch(() => undefined);
    else element.pause();
  }

  return (
    <div class={styles.screen} data-playing={playing() ? "" : undefined}>
      <video
        ref={setVideo}
        src={props.src}
        preload="metadata"
        onLoadedMetadata={(event) => {
          if (props.start > 0) event.currentTarget.currentTime = props.start;
        }}
        onTimeUpdate={(event) => {
          const seconds = event.currentTarget.currentTime;
          setPosition(seconds);
          props.onPosition(seconds);
        }}
        onDurationChange={(event) => {
          const seconds = event.currentTarget.duration;
          setDuration(Number.isFinite(seconds) ? seconds : 0);
        }}
        onPlay={() => report(true)}
        onPause={() => report(false)}
        onError={() => {
          report(false);
          setFailed(true);
        }}
      />
      <Show
        when={!failed()}
        fallback={
          <div class={styles.notice} role="status">
            <Icon name="warning" size={20} />
            <p>이 파일을 앱에서 재생할 수 없어요.</p>
          </div>
        }
      >
        {/* The play button does the same for the keyboard. */}
        <div class={styles.surface} onClick={toggle} />
        <div class={styles.controls}>
          <Slider
            kind="seek"
            label={`${props.title} 재생 위치`}
            value={position()}
            max={duration()}
            format={(value) => `${formatClock(value)} / ${formatClock(duration())}`}
            onChange={(seconds) => {
              const element = video();
              if (element && duration()) element.currentTime = seconds;
            }}
          />
          <div class={styles.row}>
            <IconButton
              icon={playing() ? "pause" : "play"}
              label={playing() ? "일시정지" : "재생"}
              shape="player"
              onClick={toggle}
            />
            <span class={styles.volume}>
              <IconButton
                icon={props.muted ? "muted" : "volume"}
                label={props.muted ? "음소거 해제" : "음소거"}
                shape="player"
                onClick={() => props.onToggleSound()}
              />
              <span class={styles.level}>
                <Slider
                  kind="volume"
                  label={`${props.title} 음량`}
                  value={props.muted ? 0 : props.volume}
                  max={100}
                  format={(value) => `${value}%`}
                  onChange={(value) => {
                    if (props.muted) props.onToggleSound();
                    props.onVolume(value);
                  }}
                />
              </span>
            </span>
            <span class={styles.time}>
              {formatClock(position())} / {formatClock(duration())}
            </span>
          </div>
        </div>
      </Show>
    </div>
  );
}
