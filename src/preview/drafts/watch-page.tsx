import { toast } from "@ui-sdk/solid/toast";
import { createStore, For, Show, untrack } from "solid-js";
import { Avatar } from "../../ui/components/avatar";
import { IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { Menu } from "../../ui/components/menu";
import { Segmented } from "../../ui/components/segmented";
import { formatClock, formatDate } from "../../ui/format";
import { Panel } from "../../ui/layout/panel";
import type { Video } from "./fixtures";
import { later } from "./later";
import {
  findChannel,
  findPlaylist,
  isIn,
  library,
  ownPlaylists,
  playlistVideos,
  takesPart,
} from "./library";
import { SaveToPlaylist } from "./new-playlist";
import { createPlayback, type Playback } from "./playback";
import { Player } from "./player";
import { autoplay, glow, panelOpen, repeat, shuffled } from "./preferences";
import type { Queue } from "./queue-list";
import { href, navigate } from "./route";
import { createSetlists } from "./setlists";
import { TagsButton } from "./tags-button";
import { WatchMenuItems } from "./video-menu";
import { description, firstNotes, songs } from "./watch-fixtures";
import styles from "./watch-page.module.css";
import { WatchPanel } from "./watch-panel";

const ranges = [
  { value: "all", label: "전체" },
  { value: "songs", label: "노래만", icon: "music" },
  { value: "talk", label: "잡담만", icon: "talk" },
] as const;

const queueNames = { video: "동영상", live: "라이브", short: "Shorts" };

/** The ids in `order` first. The rest keeps its order. */
function inOrder(videos: Video[], order: string[] | undefined) {
  if (!order) return videos;
  const place = (video: Video) => {
    const index = order.indexOf(video.id);
    return index < 0 ? order.length : index;
  };
  return [...videos].sort((a, b) => place(a) - place(b));
}

function queueOf(video: Video, playlistId: string | undefined): Queue {
  const playlist = playlistId ? findPlaylist(playlistId) : undefined;
  if (playlist && isIn(playlist, video.id)) {
    return {
      name: playlist.name,
      playlist: playlist.id,
      own: !playlist.channelId,
      videos: inOrder(playlistVideos(playlist), shuffled()),
    };
  }
  const others = library.videos.filter(
    (other) =>
      takesPart(other, video.channelId) &&
      other.kind === video.kind &&
      ((!other.hidden && other.broadcast?.state !== "scheduled") || other.id === video.id),
  );
  return { name: queueNames[video.kind], own: false, videos: inOrder(others, shuffled()) };
}

// Set while one video leads to the next, so the next one starts by itself.
let carryOn = false;
/** The notes of each video. */
const [notes, setNotes] = createStore<Record<string, string>>({});

/** Stays mounted for one video, so `video` never changes. */
export function WatchPage(props: { video: Video; playlist?: string; at?: number }) {
  const queue = () => queueOf(props.video, props.playlist);
  const videoSongs = () => (props.video.kind === "live" ? songs : []);
  const place = () => queue().videos.findIndex((video) => video.id === props.video.id);

  function open(target: Video | undefined, playing: boolean) {
    if (!target) return false;
    carryOn = playing;
    navigate({ page: "watch", id: target.id, playlist: queue().playlist });
    return true;
  }

  const { duration, start } = untrack(() => ({
    duration: props.video.durationSeconds,
    start: props.at ?? Math.floor(props.video.durationSeconds * (props.video.watched ?? 0)),
  }));
  const playback = createPlayback(duration, start, untrack(videoSongs), {
    playing: carryOn,
    onEnd: () => {
      if (repeat() === "one") return true;
      const { videos } = queue();
      const next = videos[place() + 1] ?? (repeat() === "list" ? videos[0] : undefined);
      if (next?.id === props.video.id) return true;
      if (autoplay()) open(next, true);
      return false;
    },
  });
  carryOn = false;
  const setlists = createSetlists();
  const move = (step: number) => {
    const target = queue().videos[place() + step];
    return target && (() => void open(target, playback.playing()));
  };
  const text = () => notes[props.video.id] ?? (props.video.kind === "live" ? firstNotes : "");

  return (
    <Panel fixed>
      <div class={styles.watch}>
        <div class={styles.layout} data-panel={panelOpen() ? "" : undefined}>
          <div class={styles.main}>
            <Player
              poster={props.video.thumbnail}
              playback={playback}
              songs={videoSongs()}
              onPrevious={move(-1)}
              onNext={move(1)}
            />
            <div class={styles.details}>
              <h1 class={styles.title}>{props.video.title}</h1>
              <div class={styles.row}>
                <Channels video={props.video} />
                <Show when={props.video.kind === "live"}>
                  <Segmented
                    label="재생 범위"
                    value={playback.range()}
                    options={[...ranges]}
                    onChange={playback.setRange}
                  />
                </Show>
                <Tools video={props.video} />
              </div>
              <Description video={props.video} playback={playback} />
            </div>
          </div>
          <Show when={panelOpen()}>
            <div class={styles.side}>
              <WatchPanel
                video={props.video}
                queue={queue()}
                playback={playback}
                setlists={setlists}
                notes={text()}
                onNotesChange={(value) => setNotes((draft) => void (draft[props.video.id] = value))}
              />
            </div>
          </Show>
          {/* Light that spills out of the picture. Only the dark theme shows it. */}
          <Show when={glow() && props.video.thumbnail}>
            {(image) => (
              <div class={styles.glow} aria-hidden="true">
                <img src={image()} alt="" />
              </div>
            )}
          </Show>
        </div>
      </div>
    </Panel>
  );
}

function Channels(props: { video: Video }) {
  const channels = () => [props.video.channelId, ...props.video.collaborators].map(findChannel);
  const others = () => channels().length - 1;
  return (
    <a
      class={styles.channels}
      href={href({ page: "channel", id: props.video.channelId, tab: "videos" })}
    >
      <span class={styles.avatars}>
        <For each={channels()}>
          {(channel) => <Avatar name={channel.name} image={channel.image} size="md" />}
        </For>
      </span>
      <span class={styles.channel}>
        {channels()[0].name}
        {others() > 0 ? ` 외 ${others()}명` : ""}
      </span>
    </a>
  );
}

function Tools(props: { video: Video }) {
  return (
    <div class={styles.tools} role="toolbar" aria-label="영상 도구">
      <IconButton icon="capture" label="캡처" shape="tool" onClick={later} />
      <IconButton icon="clip" label="클립" shape="tool" onClick={later} />
      <IconButton
        icon="link"
        label="링크 복사"
        shape="tool"
        onClick={() => void toast.success("링크를 복사했어요.")}
      />
      <SaveToPlaylist
        videoIds={[props.video.id]}
        trigger={(trigger) => (
          <IconButton {...trigger} icon="playlistAdd" label="재생목록에 저장" shape="tool" />
        )}
      />
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton {...trigger} icon="more" label="영상 메뉴" shape="tool" />
        )}
      >
        <WatchMenuItems video={props.video} />
      </Menu>
    </div>
  );
}

function Description(props: { video: Video; playback: Playback }) {
  const lists = () => ownPlaylists().filter((playlist) => isIn(playlist, props.video.id));
  return (
    <section class={styles.description} aria-label="설명">
      <div class={styles.facts}>
        <time datetime={props.video.publishedOn}>{formatDate(props.video.publishedOn)}</time>
        <span class={styles.quality}>1080p</span>
        <Show when={props.video.kind !== "short"}>
          <TagsButton video={props.video} />
        </Show>
      </div>
      <For each={description}>{(line) => <p>{line}</p>}</For>
      <Show when={props.video.kind === "live"}>
        <ul class={styles.chapters}>
          <For each={songs}>
            {(song) => (
              <li>
                <button type="button" onClick={() => props.playback.seek(song.start)}>
                  {formatClock(song.start)}
                </button>
                {song.title}
              </li>
            )}
          </For>
        </ul>
      </Show>
      <Show when={lists().length > 0}>
        <ul class={styles.lists} aria-label="이 영상을 담은 재생목록">
          <For each={lists()}>
            {(playlist) => (
              <li>
                <a href={href({ page: "playlist", id: playlist.id })}>
                  <Icon name="playlist" size={14} />
                  {playlist.name}
                </a>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </section>
  );
}
