import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  Loading,
  Match,
  onSettled,
  Show,
  Switch,
} from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { ErrorText } from "../../ui/components/error-text";
import { Icon } from "../../ui/components/icon";
import { Slider } from "../../ui/components/slider";
import { Tooltip } from "../../ui/components/tooltip";
import { formatClock } from "../../ui/format";
import type { Engine, EngineEvents } from "../engine";
import { closedToTray, pauseWhenHidden } from "../hidden";
import { Embed } from "../online/embed";
import type { PlayerSource } from "../source";
import { File } from "./file";
import { Frame } from "./frame";
import { multiview, type Entry } from "./multiview";
import styles from "./multiview-screen.module.css";

/** One video on the stage, which plays its saved file, or online, on its own. */
export function Cell(props: {
  entry: Entry;
  source: PlayerSource;
  loud: boolean;
  onToggleSound: () => void;
  onRemove: () => void;
  /** In the seconds of what plays. */
  onPosition: (seconds: number) => void;
  /** Hands out the player while it is on the page, so the toolbar can play every cell. */
  onEngine: (engine: Engine | undefined) => void;
  onPlaying: (playing: boolean) => void;
}) {
  /** Counts the loads, so a new one reads the item again and starts a new player. */
  const [load, setLoad] = createSignal(1);
  /** Where the video was, which the next load goes on from. A broadcast that airs has no place. */
  let reached = 0;
  const [volume, setVolume] = createSignal(100);
  const [problem, setProblem] = createSignal<string>();
  const live = () => props.entry.live ?? false;

  const screen = (mount: Mount, failure: () => JSX.Element) => (
    <Show when={load()} keyed>
      {(_load) => (
        <Screen
          mount={mount}
          title={props.entry.title}
          live={live()}
          muted={!props.loud}
          onPosition={(seconds) => {
            reached = seconds;
            props.onPosition(seconds);
          }}
          volume={volume()}
          onVolume={setVolume}
          onToggleSound={props.onToggleSound}
          onEngine={props.onEngine}
          onPlaying={props.onPlaying}
          failure={failure()}
        />
      )}
    </Show>
  );

  function Saved() {
    const playable = createMemo(() => {
      load();
      return props.source.playable(props.entry.id);
    });
    return (
      <Show when={playable().version} fallback={<Notice text="저장된 파일이 없어요." />}>
        {(version) => (
          <Show
            when={playable().seekable}
            fallback={
              <Notice
                text={
                  <Show when={problem()} fallback="이 파일을 앱에서 재생할 수 없어요.">
                    {(message) => <ErrorText error={message()} />}
                  </Show>
                }
              >
                <Button
                  size="sm"
                  icon="play"
                  onClick={() =>
                    props.source.open(props.entry.id).catch((error) => setProblem(String(error)))
                  }
                >
                  기본 플레이어로 열기
                </Button>
              </Notice>
            }
          >
            {screen(
              (host, events) => {
                const src = props.source.mediaUrl(props.entry.id, version());
                return new File(host, src, reached, events);
              },
              () => (
                <Notice text="이 파일을 앱에서 재생할 수 없어요." />
              ),
            )}
          </Show>
        )}
      </Show>
    );
  }

  return (
    <Frame
      id={props.entry.id}
      title={props.entry.title}
      buttons={
        <>
          <Show when={live() || !props.entry.online}>
            <IconButton
              icon="comment"
              label={multiview.hasChat(props.entry.id) ? "채팅 닫기" : "채팅 열기"}
              size="sm"
              onClick={() => multiview.toggleChat(props.entry.id)}
            />
          </Show>
          <IconButton
            icon={props.loud ? "volume" : "muted"}
            label={props.loud ? "음소거" : "음소거 해제"}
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
        </>
      }
    >
      <Errored fallback={(error) => <Notice text={<ErrorText error={error()} />} />}>
        <Loading fallback={<div class={styles.screen} />}>
          <Show when={props.entry.online} fallback={<Saved />}>
            {(video) =>
              screen(
                (host, events, muted) =>
                  // Only the public embed plays here. The signed-in window cannot join a cell.
                  new Embed(
                    host,
                    "",
                    video(),
                    live() ? undefined : reached || undefined,
                    {
                      ...events,
                      onRate: () => undefined,
                      onVideo: (found) => {
                        if (found.title !== props.entry.title || found.live !== live())
                          multiview.update(props.entry.id, found);
                      },
                    },
                    { muted },
                  ),
                () => (
                  <Notice text="여기서는 영상을 볼 수 없어요">
                    <Button
                      size="sm"
                      icon="youtube"
                      onClick={() => void props.source.online.browse(video())}
                    >
                      YouTube에서 열기
                    </Button>
                  </Notice>
                ),
              )
            }
          </Show>
        </Loading>
      </Errored>
    </Frame>
  );
}

function Notice(props: { text: JSX.Element; children?: JSX.Element }) {
  return (
    <div class={[styles.screen, styles.notice]} role="status">
      <Icon name="warning" size={20} />
      <p>{props.text}</p>
      {props.children}
    </div>
  );
}

/** Puts a player into `host`. */
type Mount = (host: HTMLElement, events: EngineEvents, muted: boolean) => Engine;

/** The parts of the player that a cell has room for. Keys stay with the watch page. */
function Screen(props: {
  mount: Mount;
  title: string;
  /** Airs now, so it has no place to seek to. */
  live: boolean;
  muted: boolean;
  onPosition: (seconds: number) => void;
  /** In percent, for this cell alone. */
  volume: number;
  onVolume: (level: number) => void;
  onToggleSound: () => void;
  onEngine: (engine: Engine | undefined) => void;
  onPlaying: (playing: boolean) => void;
  /** Shows in place of a video that does not play. */
  failure: JSX.Element;
}) {
  let host!: HTMLDivElement;
  const [engine, setEngine] = createSignal<Engine>();
  pauseWhenHidden(() => engine()?.pause());
  const [position, setPosition] = createSignal(0);
  const [duration, setDuration] = createSignal(0);
  const [playing, setPlaying] = createSignal(false);
  const [failed, setFailed] = createSignal(false);

  function report(on: boolean) {
    setPlaying(on);
    props.onPlaying(on);
  }

  onSettled(() => {
    const mounted = props.mount(
      host,
      {
        onTime: (seconds) => {
          setPosition(seconds);
          props.onPosition(seconds);
        },
        onLength: setDuration,
        onPlaying: report,
        onEnded: () => undefined,
        onError: () => {
          report(false);
          setFailed(true);
          props.onEngine(undefined);
        },
      },
      props.muted,
    );
    setEngine(mounted);
    props.onEngine(mounted);
    return () => {
      mounted.dispose();
      props.onEngine(undefined);
      // The next load may find nothing to play, and then no player reports.
      props.onPlaying(false);
    };
  });

  let started = false;
  createEffect(
    () => ({ player: engine(), level: props.volume, mute: props.muted }),
    ({ player, level, mute }) => {
      if (!player) return;
      player.setVolume(level / 100, mute);
      // Starts only once its sound is set, so a muted cell never makes a sound.
      if (started) return;
      started = true;
      if (!closedToTray()) player.play();
    },
  );

  const toggle = () => (playing() ? engine()?.pause() : engine()?.play());

  return (
    <div class={styles.screen} data-playing={playing() ? "" : undefined}>
      <div class={styles.host} ref={(element) => (host = element)} />
      <Switch>
        <Match when={failed()}>{props.failure}</Match>
        <Match when={engine()}>
          {/* The play button does the same for the keyboard. */}
          <div class={styles.surface} onClick={toggle} />
          <div class={styles.controls}>
            <Show when={!props.live}>
              <Slider
                kind="seek"
                label={`${props.title} 재생 위치`}
                value={position()}
                max={duration()}
                format={(value) => `${formatClock(value)} / ${formatClock(duration())}`}
                onChange={(seconds) => {
                  if (duration()) engine()?.seek(seconds);
                }}
              />
            </Show>
            <div class={styles.row}>
              <IconButton
                icon={playing() ? "pause" : "play"}
                label={playing() ? "일시정지" : "재생"}
                shape="player"
                onClick={toggle}
              />
              <span class={styles.time}>
                {props.live ? "라이브" : `${formatClock(position())} / ${formatClock(duration())}`}
              </span>
              <Tooltip
                label="음량"
                render={(trigger) => (
                  <span {...trigger} class={styles.volume}>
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
                )}
              />
            </div>
          </div>
        </Match>
      </Switch>
    </div>
  );
}
