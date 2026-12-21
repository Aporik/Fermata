import { For, Show } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { DragHandle, SortableList } from "../../ui/components/sortable-list";
import { Icon } from "../../ui/components/icon";
import { MenuItem } from "../../ui/components/menu";
import { VideoRow } from "../../ui/layout/video-row";
import type { Video } from "./fixtures";
import { findChannel, movePlaylistItem, takeOutOfPlaylist } from "./library";
import { repeat, setRepeat, setShuffled, shuffled } from "./preferences";
import styles from "./queue-list.module.css";
import { href } from "./route";
import { VideoMenuItems } from "./video-menu";

/** What plays before and after the video. */
export interface Queue {
  name: string;
  /** Id of the playlist, when the queue is one. */
  playlist?: string;
  /** Whether the user made the list, so its order is theirs to change. */
  own: boolean;
  videos: Video[];
}

const repeats = {
  off: { label: "반복 안 함", next: "list" },
  list: { label: "목록 반복", next: "one" },
  one: { label: "한 영상 반복", next: "off" },
} as const;

export function QueueList(props: { queue: Queue; current: string }) {
  const index = () => props.queue.videos.findIndex((video) => video.id === props.current);

  function shuffle() {
    if (shuffled()) return setShuffled(undefined);
    const rest = props.queue.videos.map((video) => video.id).filter((id) => id !== props.current);
    for (let last = rest.length - 1; last > 0; last--) {
      const other = Math.floor(Math.random() * (last + 1));
      [rest[last], rest[other]] = [rest[other], rest[last]];
    }
    setShuffled([props.current, ...rest]);
  }

  return (
    <>
      <header class={styles.queue}>
        <Icon name="playlist" />
        <h2>{props.queue.name}</h2>
        <span class={styles.count}>
          {index() + 1} / {props.queue.videos.length}
        </span>
        <IconButton
          icon={repeat() === "one" ? "repeatOne" : "repeat"}
          label={repeats[repeat()].label}
          size="sm"
          active={repeat() !== "off"}
          onClick={() => setRepeat(repeats[repeat()].next)}
        />
        <IconButton
          icon="shuffle"
          label="셔플"
          size="sm"
          active={shuffled() !== undefined}
          aria-pressed={shuffled() ? "true" : "false"}
          onClick={shuffle}
        />
      </header>
      <SortableList
        class={styles.rows}
        onMove={
          props.queue.own && !shuffled()
            ? (from, to) => movePlaylistItem(props.queue.playlist!, from, to)
            : undefined
        }
      >
        <For each={props.queue.videos}>
          {(video, place) => (
            <VideoRow
              size="compact"
              lead={
                <>
                  <Show when={props.queue.own && !shuffled()}>
                    <DragHandle label={video.title} />
                  </Show>
                  <span class={styles.place}>
                    <Show when={video.id === props.current} fallback={place() + 1}>
                      <Icon name="play" size={12} />
                    </Show>
                  </span>
                </>
              }
              current={video.id === props.current}
              title={video.title}
              meta={<span>{findChannel(video.channelId).name}</span>}
              image={video.thumbnail}
              href={href({ page: "watch", id: video.id, playlist: props.queue.playlist })}
              menu={() => (
                <VideoMenuItems video={video}>
                  <Show when={props.queue.own && video.id !== props.current}>
                    <MenuItem
                      icon="close"
                      onSelect={() => takeOutOfPlaylist(props.queue.playlist!, video.id)}
                    >
                      재생목록에서 제거
                    </MenuItem>
                  </Show>
                </VideoMenuItems>
              )}
            />
          )}
        </For>
      </SortableList>
    </>
  );
}
