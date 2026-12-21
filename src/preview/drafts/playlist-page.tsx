import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { DragHandle, SortableList } from "../../ui/components/sortable-list";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import { Menu, MenuItem, MenuRadio } from "../../ui/components/menu";
import { Thumbnail } from "../../ui/components/thumbnail";
import { formatClock } from "../../ui/format";
import { Panel } from "../../ui/layout/panel";
import { VideoRow } from "../../ui/layout/video-row";
import { formatDay } from "./day";
import {
  findChannel,
  findPlaylist,
  findVideo,
  movePlaylistItem,
  playlistVideos,
  takeOutOfPlaylist,
} from "./library";
import { PlaylistMenuItems, PlaylistName } from "./playlist-card";
import styles from "./playlist-page.module.css";
import { href, navigate } from "./route";
import { VideoMenuItems } from "./video-menu";

const sorts = [
  { value: "manual", label: "직접 지정" },
  { value: "addedNewest", label: "추가한 날짜 (최신순)" },
  { value: "addedOldest", label: "추가한 날짜 (오래된순)" },
  { value: "publishedNewest", label: "게시일 (최신순)" },
  { value: "publishedOldest", label: "게시일 (오래된순)" },
] as const;

type Sort = (typeof sorts)[number]["value"];

export function PlaylistPage(props: { id: string }) {
  const [sort, setSort] = createSignal<Sort>("manual");
  const [renaming, setRenaming] = createSignal(false);
  const playlist = () => findPlaylist(props.id);
  const own = () => !playlist().channelId;

  const rows = () => {
    const entries = playlist().items.map((item) => ({ ...item, video: findVideo(item.videoId) }));
    const date = (entry: (typeof entries)[number]) =>
      sort().startsWith("added") ? entry.addedOn : entry.video.publishedOn;
    if (sort() !== "manual") entries.sort((a, b) => date(a).localeCompare(date(b)));
    if (sort().endsWith("Newest")) entries.reverse();
    return entries.map((entry) => entry.video);
  };
  const watch = (index: number) =>
    ({ page: "watch", id: rows()[index].id, playlist: props.id }) as const;

  return (
    <Panel>
      <div class={styles.page}>
        <aside class={styles.hero}>
          <Thumbnail shape="hero" image={playlistVideos(playlist())[0]?.thumbnail} />
          <a
            class={styles.kind}
            href={
              playlist().channelId
                ? href({ page: "channel", id: playlist().channelId!, tab: "playlists" })
                : href({ page: "playlists" })
            }
          >
            재생목록
          </a>
          <h1 class={styles.name}>
            <PlaylistName
              playlist={playlist()}
              renaming={renaming()}
              onEnd={() => setRenaming(false)}
            >
              {(name) => name}
            </PlaylistName>
          </h1>
          <p class={styles.count}>영상 {rows().length}개</p>
          <div class={styles.actions}>
            <Button
              variant="primary"
              icon="play"
              disabled={rows().length === 0}
              onClick={() => navigate(watch(0))}
            >
              모두 재생
            </Button>
            <Button
              icon="shuffle"
              disabled={rows().length === 0}
              onClick={() => navigate(watch(Math.floor(Math.random() * rows().length)))}
            >
              셔플
            </Button>
            <Show when={own()}>
              <Menu
                align="end"
                trigger={(trigger) => (
                  <IconButton {...trigger} icon="more" label="재생목록 메뉴" variant="secondary" />
                )}
              >
                <PlaylistMenuItems playlist={playlist()} onRename={() => setRenaming(true)} />
              </Menu>
            </Show>
          </div>
        </aside>
        <Show
          when={rows().length > 0}
          fallback={
            <Empty icon="playlist" title="담긴 영상이 없어요">
              영상 메뉴에서 재생목록에 저장하면 여기에 나타나요.
            </Empty>
          }
        >
          <div>
            <Menu
              trigger={(trigger) => (
                <Button {...trigger} size="lg" trailingIcon="chevronDown">
                  {sorts.find((option) => option.value === sort())?.label}
                </Button>
              )}
            >
              <MenuRadio value={sort()} options={[...sorts]} onChange={setSort} />
            </Menu>
            <SortableList
              class={styles.rows}
              onMove={
                own() && sort() === "manual"
                  ? (from, to) => movePlaylistItem(props.id, from, to)
                  : undefined
              }
            >
              <For each={rows()}>
                {(video, index) => (
                  <VideoRow
                    size="row"
                    lead={
                      <>
                        <Show when={own() && sort() === "manual"}>
                          <DragHandle label={video.title} />
                        </Show>
                        <span class={styles.number}>{index() + 1}</span>
                      </>
                    }
                    title={video.title}
                    href={href({ page: "watch", id: video.id, playlist: props.id })}
                    image={video.thumbnail}
                    badge={formatClock(video.durationSeconds)}
                    dim={video.hidden}
                    meta={
                      <>
                        <span>{findChannel(video.channelId).name}</span>
                        <span>{formatDay(video.publishedOn)}</span>
                        <Show when={video.hidden}>
                          <span class={styles.hidden}>
                            <Icon name="hide" size={13} />
                            숨김
                          </span>
                        </Show>
                      </>
                    }
                    menu={() => (
                      <VideoMenuItems video={video}>
                        <Show when={own()}>
                          <MenuItem
                            icon="close"
                            onSelect={() => takeOutOfPlaylist(props.id, video.id)}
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
          </div>
        </Show>
      </div>
    </Panel>
  );
}
