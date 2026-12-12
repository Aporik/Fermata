import { toast } from "@ui-sdk/solid/toast";
import { createSignal, For, Show } from "solid-js";
import { Avatar } from "../../ui/components/avatar";
import { Button, IconButton } from "../../ui/components/button";
import { Menu } from "../../ui/components/menu";
import { Segmented } from "../../ui/components/segmented";
import { formatClock, formatDate } from "../../ui/format";
import { Panel } from "../../ui/layout/panel";
import { findChannel, findPlaylist, playlistVideos, videos, type Video } from "./fixtures";
import { later } from "./later";
import { createPlayback, type Playback } from "./playback";
import { Player } from "./player";
import { href, navigate } from "./route";
import { createSetlists } from "./setlists";
import { PlaylistItems, VideoMenuItems } from "./video-menu";
import { description, songs } from "./watch-fixtures";
import styles from "./watch-page.module.css";
import { WatchPanel, type Queue } from "./watch-panel";

const ranges = [
  { value: "all", label: "전체" },
  { value: "songs", label: "노래만", icon: "music" },
  { value: "talk", label: "잡담만", icon: "talk" },
] as const;

const queueNames = { video: "동영상", live: "라이브", short: "Shorts" };

function queueOf(video: Video, playlistId: string | undefined): Queue {
  if (playlistId) {
    const playlist = findPlaylist(playlistId);
    return { name: playlist.name, playlist: playlistId, videos: playlistVideos(playlist) };
  }
  return {
    name: queueNames[video.kind],
    videos: videos.filter(
      (other) =>
        other.channelId === video.channelId &&
        other.kind === video.kind &&
        (!other.hidden || other.id === video.id),
    ),
  };
}

/** Stays mounted for one video, so `video` never changes. */
export function WatchPage(props: { video: Video; playlist?: string }) {
  const queue = () => queueOf(props.video, props.playlist);
  const videoSongs = () => (props.video.kind === "live" ? songs : []);
  const playback = createPlayback(
    props.video.durationSeconds,
    Math.floor(props.video.durationSeconds * (props.video.watched ?? 0)),
    videoSongs(),
  );
  const setlists = createSetlists();
  const [panelOpen, setPanelOpen] = createSignal(true);

  /** Opens the video `step` places away in the queue, when there is one. */
  const move = (step: number) => {
    const list = queue().videos;
    const target = list[list.findIndex((video) => video.id === props.video.id) + step];
    return target && (() => navigate({ page: "watch", id: target.id, playlist: props.playlist }));
  };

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
              panelOpen={panelOpen()}
              onTogglePanel={() => setPanelOpen(!panelOpen())}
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
              />
            </div>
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
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton {...trigger} icon="playlistAdd" label="재생목록에 저장" shape="tool" />
        )}
      >
        <PlaylistItems />
      </Menu>
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton {...trigger} icon="more" label="영상 메뉴" shape="tool" />
        )}
      >
        <VideoMenuItems video={props.video} />
      </Menu>
    </div>
  );
}

function Description(props: { video: Video; playback: Playback }) {
  return (
    <section class={styles.description} aria-label="설명">
      <div class={styles.facts}>
        <time datetime={props.video.publishedOn}>{formatDate(props.video.publishedOn)}</time>
        <span class={styles.quality}>1080p</span>
        <Show when={props.video.tags.length > 0}>
          <Button variant="ghost" size="sm" icon="tag" onClick={later}>
            {props.video.tags.join(", ")}
          </Button>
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
    </section>
  );
}
