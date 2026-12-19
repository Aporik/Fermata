import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, Errored, For, Loading, Show } from "solid-js";
import type { On, Playable } from "../desktop/bindings";
import { exportTo } from "../player/clips/export";
import { SongExportDialog, type Performance } from "../player/clips/song-export";
import type { OnlineMedia } from "../player/online/online";
import { Player, type PlayerControls, type Program, type Step } from "../player/player";
import { liveProgram } from "../player/program";
import type { Row } from "../player/setlists/setlists";
import type { PlayerSource } from "../player/source";
import { rowKey, tracksOf, type Track } from "../player/tracks";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Icon } from "../ui/components/icon";
import { Panel } from "../ui/layout/panel";
import { VideoRow } from "../ui/layout/video-row";
import watch from "../player/player-screen.module.css";
import {
  artistsOf,
  cycleRepeat,
  failed,
  finished,
  go,
  goVideo,
  keepOffset,
  keptOffset,
  neighbor,
  playingEntry,
  playPlace,
  queue,
  toggleShuffle,
  trackKey,
  videoNeighbor,
  type Entry,
  type Queue,
} from "./queue";
import styles from "./listen-screen.module.css";

/** From this far into a song, Previous restarts it. */
const RESTART = 3;

const repeats = {
  off: { label: "반복 안 함", icon: "repeat" },
  all: { label: "전체 반복", icon: "repeat" },
  one: { label: "한 곡 반복", icon: "repeatOne" },
} as const;

/** One play of an entry, as found when it started. Later edits leave it as it is. */
interface Found {
  entry: Entry;
  index: number;
  turn: number;
  playable: Playable;
  on: On;
  track: Track;
  row: Row | undefined;
  online: OnlineMedia | undefined;
  src: string | undefined;
  program: Program | undefined;
}

type Play = Found | { index: number; turn: number; failed: true };

/** Song mode: the queue's songs one after another, each only for its own stretch. */
export function ListenScreen(props: { source: PlayerSource }) {
  return (
    <Panel fixed>
      <Show
        when={queue()}
        fallback={
          <Empty icon="music" title="재생할 노래가 없어요">
            영상의 노래나 찾은 노래에서 노래 모드를 시작해요.
          </Empty>
        }
      >
        {(state) => <Listening state={state()} source={props.source} />}
      </Show>
    </Panel>
  );
}

function Listening(props: { state: Queue; source: PlayerSource }) {
  /** The play under way, which only a new turn or entry replaces. */
  const current = createMemo(
    () => {
      const found = playingEntry(props.state);
      return found && !props.state.stopped ? { ...found, turn: props.state.turn } : undefined;
    },
    { equals: (a, b) => a?.index === b?.index && a?.turn === b?.turn },
  );
  const play = createMemo(async (): Promise<Play | undefined> => {
    const wanted = current();
    if (!wanted) return undefined;
    try {
      return await find(props.source, wanted.entry, wanted.index, wanted.turn);
    } catch {
      return { index: wanted.index, turn: wanted.turn, failed: true };
    }
  });
  const [position, setPosition] = createSignal(0);
  const [length, setLength] = createSignal(0);
  const [controls, setControls] = createSignal<PlayerControls>();
  const [gain, setGain] = createSignal(1);
  const [extracting, setExtracting] = createSignal<Performance>();

  /** Skips an entry that cannot play, saying so once. */
  function skip(index: number) {
    const entry = failed(index);
    if (entry) toast.error("재생하지 못해 건너뛰었어요.", { description: entry.title });
  }

  createEffect(
    () => play(),
    (found) => {
      if (found && "failed" in found) skip(found.index);
    },
  );

  /** What plays, once found. */
  const shown = (): Found | undefined => {
    const found = play();
    return found && !("failed" in found) ? found : undefined;
  };

  // The saved version's loudness, as the watch page plays it.
  createEffect(
    () => {
      const found = shown();
      const version = found?.online ? null : found?.playable.version;
      return found && version ? { item: found.entry.item, version } : undefined;
    },
    (saved) => {
      setGain(1);
      if (!saved) return;
      let live = true;
      void props.source
        .gain(saved.item, saved.version)
        .catch(() => null)
        .then((level) => {
          if (live) setGain(level ?? 1);
        });
      return () => {
        live = false;
      };
    },
  );

  const steps = (found: Found): { previous: Step; next: Step } => ({
    previous: {
      go: () => {
        const back = neighbor(props.state, -1);
        if (position() - found.track.start >= RESTART || back === undefined)
          controls()?.seek(found.track.start, true);
        else go(-1);
      },
      video: videoNeighbor(props.state, -1) === undefined ? undefined : () => goVideo(-1),
    },
    next: {
      go: neighbor(props.state, 1) === undefined ? undefined : () => go(1),
      video: videoNeighbor(props.state, 1) === undefined ? undefined : () => goVideo(1),
    },
  });

  /** Opens the stream on the watch page where the song is now. */
  function original(found: Found) {
    const at = Math.max(position(), found.track.start);
    const where = `${found.entry.item}${found.online ? "/online" : ""}@${at.toFixed(3)}`;
    location.hash = `play/${where}`;
  }

  return (
    <div class={watch.watch}>
      <div class={watch.layout}>
        <div class={watch.main}>
          <Errored fallback={(error) => <Alert tone="danger" title={String(error())} />}>
            <Loading
              fallback={
                <div
                  class={[styles.loading, watch.skeleton]}
                  role="status"
                  aria-label="불러오는 중"
                >
                  <div class={watch.frame} />
                  <span />
                  <span />
                </div>
              }
            >
              <Show
                when={play()}
                keyed
                fallback={
                  <div class={watch.frame}>
                    <Empty icon="music" title="재생할 수 있는 노래가 없어요">
                      목록에서 다른 노래를 골라 보세요.
                    </Empty>
                  </div>
                }
              >
                {(found) => (
                  <Show
                    when={"failed" in found ? undefined : found}
                    keyed
                    fallback={<div class={watch.frame} />}
                  >
                    {(playing) => (
                      <Song
                        found={playing}
                        steps={steps(playing)}
                        gain={gain()}
                        length={length()}
                        onPosition={(seconds) => {
                          setPosition(seconds);
                          keepOffset(playing.turn, seconds - playing.track.start);
                        }}
                        onLength={setLength}
                        onControls={setControls}
                        onError={() => skip(playing.index)}
                        onOriginal={() => original(playing)}
                        onExtract={() => {
                          const row = playing.row;
                          if (row) setExtracting({ row, track: playing.track });
                        }}
                      />
                    )}
                  </Show>
                )}
              </Show>
            </Loading>
          </Errored>
        </div>
        <div class={watch.side}>
          <QueueList state={props.state} />
        </div>
      </div>
      <SongExportDialog
        song={extracting()}
        duration={length() > 0 ? length() : Infinity}
        position={position}
        video={shown()?.playable.video ?? false}
        onClose={() => setExtracting(undefined)}
        onExport={(range, mode) => {
          const found = shown();
          if (!found) return;
          void exportTo({
            source: props.source,
            item: found.entry.item,
            target: { kind: "song", id: crypto.randomUUID(), ...range },
            name: range.title,
            mode,
          });
        }}
      />
    </div>
  );
}

/** Reads what an entry plays now. Fails when nothing found plays it. */
async function find(
  source: PlayerSource,
  entry: Entry,
  index: number,
  turn: number,
): Promise<Play> {
  const fail: Play = { index, turn, failed: true };
  const playable = await source.playable(entry.item);
  // An item that cannot play its own media in the app plays online.
  const local = playable.version !== null && playable.seekable && entry.on !== "remote";
  const on: On = local ? "item" : "remote";
  if (!local && !playable.youtube) return fail;
  const view = await source.setlists.view(entry.item, { on, length: null });
  const track = tracksOf(view.tracks).find((candidate) => trackKey(candidate) === entry.key);
  if (!track) return fail;
  const row = track.row
    ? view.rows.find((candidate) => rowKey(candidate.key) === entry.key)
    : undefined;
  const program =
    local && playable.program ? liveProgram(entry.item, playable.program, source) : undefined;
  return {
    entry,
    index,
    turn,
    playable,
    on,
    track,
    row,
    online:
      !local && playable.youtube
        ? { video: playable.youtube, title: playable.title, source: source.online }
        : undefined,
    src:
      local && playable.version !== null && !program
        ? source.mediaUrl(entry.item, playable.version)
        : undefined,
    program,
  };
}

function Song(props: {
  found: Found;
  steps: { previous: Step; next: Step };
  gain: number;
  length: number;
  onPosition: (seconds: number) => void;
  onLength: (seconds: number) => void;
  onControls: (controls: PlayerControls) => void;
  onError: () => void;
  onOriginal: () => void;
  onExtract: () => void;
}) {
  const songs = () => props.found.row?.songs ?? [];
  const title = () =>
    songs().length > 0
      ? songs()
          .map((song) => song.title)
          .join(" + ")
      : props.found.track.title;
  const artist = () => artistsOf(songs());
  return (
    <>
      <Player
        src={props.found.src}
        program={props.found.program}
        online={props.found.online}
        start={props.found.track.start + keptOffset(props.found.turn)}
        range={{ start: props.found.track.start, end: props.found.track.end }}
        estimated={props.found.track.estimated}
        steps={props.steps}
        gain={props.gain}
        onEnded={finished}
        onError={props.onError}
        onPosition={props.onPosition}
        onLength={props.onLength}
        onControls={props.onControls}
      />
      <div class={watch.details}>
        <div>
          <h1 class={watch.title}>{title()}</h1>
          <Show when={artist()}>{(name) => <p class={styles.artist}>{name()}</p>}</Show>
        </div>
        <div class={watch.row}>
          <Show when={props.found.playable.channel} fallback={<span class={watch.channel} />}>
            {(channel) => (
              <a class={watch.channel} href={`#channel/${channel().id}`}>
                <Avatar name={channel().name} size="md" />
                <span>{channel().name}</span>
              </a>
            )}
          </Show>
          <div class={watch.tools} role="toolbar" aria-label="노래 도구">
            <Show when={props.found.on === "item" && props.found.row}>
              <IconButton
                icon="download"
                label="이 곡 추출"
                shape="tool"
                onClick={props.onExtract}
              />
            </Show>
          </div>
        </div>
        <div class={styles.stream}>
          <Icon name="film" size={16} />
          <span class={styles.streamTitle}>{props.found.playable.title}</span>
          <Button size="sm" onClick={props.onOriginal}>
            원본 방송으로 보기
          </Button>
        </div>
      </div>
    </>
  );
}

function QueueList(props: { state: Queue }) {
  const count = () => props.state.order.length;
  return (
    <section class={styles.queue} aria-label="노래 목록">
      <header class={styles.header}>
        <Icon name="music" />
        <h2>노래 모드</h2>
        <span class={styles.count}>
          {props.state.at + 1} / {count()}
        </span>
        <IconButton
          icon={repeats[props.state.repeat].icon}
          label={repeats[props.state.repeat].label}
          size="sm"
          active={props.state.repeat !== "off"}
          onClick={cycleRepeat}
        />
        <IconButton
          icon="shuffle"
          label={props.state.shuffled ? "셔플 끄기" : "셔플"}
          size="sm"
          active={props.state.shuffled}
          onClick={toggleShuffle}
        />
      </header>
      <ol class={styles.rows}>
        <For each={props.state.order}>
          {(index, place) => (
            <VideoRow
              size="compact"
              lead={
                <span class={styles.place}>
                  <Show when={place() === props.state.at} fallback={place() + 1}>
                    <Icon name="play" size={12} />
                  </Show>
                </span>
              }
              current={place() === props.state.at}
              dim={props.state.failed.includes(index)}
              title={props.state.entries[index].title}
              meta={
                <span>
                  {[props.state.entries[index].artist, props.state.entries[index].stream]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              }
              image={props.state.entries[index].image}
              onOpen={() => playPlace(place())}
            />
          )}
        </For>
      </ol>
    </section>
  );
}
