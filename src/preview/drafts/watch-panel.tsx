import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { Menu } from "../../ui/components/menu";
import { GlassTabs } from "../../ui/components/segmented";
import { VideoRow } from "../../ui/layout/video-row";
import { findChannel, type Video } from "./fixtures";
import { later } from "./later";
import { Moment, Moments } from "./moment";
import type { Playback } from "./playback";
import { href } from "./route";
import { SetlistTab } from "./setlist-tab";
import type { Setlists } from "./setlists";
import { VideoMenuItems } from "./video-menu";
import { chat, notes } from "./watch-fixtures";
import styles from "./watch-panel.module.css";

/** What plays before and after the video. */
export interface Queue {
  name: string;
  playlist?: string;
  videos: Video[];
}

export function WatchPanel(props: {
  video: Video;
  queue: Queue;
  playback: Playback;
  setlists: Setlists;
}) {
  const live = () => props.video.kind === "live";
  const tabs = () => [
    ...(live()
      ? [
          { value: "chat", label: "채팅" },
          { value: "songs", label: "세트리스트" },
        ]
      : []),
    { value: "queue", label: "재생목록" },
    { value: "notes", label: "메모" },
  ];

  return (
    <aside class={styles.panel} aria-label="보조 패널">
      <Tabs class={styles.tabs} defaultValue={live() && !props.queue.playlist ? "chat" : "queue"}>
        <div class={styles.bar}>
          <GlassTabs label="보조 패널" tabs={tabs()} />
        </div>
        <Show when={live()}>
          <TabsPanel class={styles.scroll} value="chat">
            <Chat />
          </TabsPanel>
          <TabsPanel class={styles.scroll} value="songs">
            <SetlistTab setlists={props.setlists} playback={props.playback} />
          </TabsPanel>
        </Show>
        <TabsPanel class={styles.scroll} value="queue">
          <QueueList queue={props.queue} current={props.video.id} />
        </TabsPanel>
        <TabsPanel class={styles.scroll} value="notes">
          <Notes playback={props.playback} />
        </TabsPanel>
      </Tabs>
    </aside>
  );
}

function Chat() {
  const [translated, setTranslated] = createSignal(false);
  return (
    <>
      <div class={styles.view}>
        <IconButton
          icon="translate"
          label={translated() ? "원문 보기" : "번역 보기"}
          variant="glass"
          active={translated()}
          onClick={() => setTranslated(!translated())}
        />
      </div>
      <ul class={styles.chat}>
        <For each={chat}>
          {(message) => (
            <li>
              <span class={styles.author} data-tone={message.member ? "success" : undefined}>
                {message.author}
                <Show when={message.member}>
                  <span role="img" aria-label="회원">
                    <Icon name="members" size={13} />
                  </span>
                </Show>
              </span>
              {(translated() && message.translation) || message.text}
            </li>
          )}
        </For>
      </ul>
    </>
  );
}

function Notes(props: { playback: Playback }) {
  return (
    <>
      <Moments>
        <For each={notes}>
          {(note) => (
            <Moment lead={<Icon name="edit" size={14} />} at={note.at} onSeek={props.playback.seek}>
              {note.text}
            </Moment>
          )}
        </For>
      </Moments>
      <div class={styles.create}>
        <Button variant="glass" icon="edit" onClick={later}>
          메모 쓰기
        </Button>
      </div>
    </>
  );
}

function QueueList(props: { queue: Queue; current: string }) {
  const index = () => props.queue.videos.findIndex((video) => video.id === props.current);
  return (
    <>
      <header class={styles.queue}>
        <Icon name="playlist" />
        <h2>{props.queue.name}</h2>
        <span class={styles.count}>
          {index() + 1} / {props.queue.videos.length}
        </span>
        <IconButton icon="repeat" label="반복" size="sm" onClick={later} />
        <IconButton icon="shuffle" label="셔플" size="sm" onClick={later} />
      </header>
      <ol class={styles.rows}>
        <For each={props.queue.videos}>
          {(video, place) => (
            <VideoRow
              size="compact"
              lead={
                <Show when={video.id === props.current} fallback={place() + 1}>
                  <span class={styles.playing}>
                    <Icon name="play" size={12} />
                  </span>
                </Show>
              }
              current={video.id === props.current}
              title={video.title}
              meta={findChannel(video.channelId).name}
              image={video.thumbnail}
              href={href({ page: "watch", id: video.id, playlist: props.queue.playlist })}
              menu={
                <Menu
                  align="end"
                  trigger={(trigger) => (
                    <IconButton {...trigger} icon="moreVertical" label="영상 메뉴" size="sm" />
                  )}
                >
                  <VideoMenuItems video={video} />
                </Menu>
              }
            />
          )}
        </For>
      </ol>
    </>
  );
}
