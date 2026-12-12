import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { Menu, MenuItem, MenuRadio } from "../../ui/components/menu";
import { Thumbnail } from "../../ui/components/thumbnail";
import { Panel } from "../../ui/layout/panel";
import { VideoRow } from "../../ui/layout/video-row";
import { formatDay } from "./day";
import { findChannel, findPlaylist, playlistVideos } from "./fixtures";
import { later } from "./later";
import { PlaylistMenu } from "./playlist-card";
import styles from "./playlist-page.module.css";
import { href, navigate } from "./route";
import { VideoMenuItems } from "./video-menu";

const sorts = [
  { value: "manual", label: "직접 지정" },
  { value: "newest", label: "최신순" },
  { value: "title", label: "제목순" },
] as const;

export function PlaylistPage(props: { id: string }) {
  const [sort, setSort] = createSignal<(typeof sorts)[number]["value"]>("manual");
  const playlist = () => findPlaylist(props.id);
  const rows = () => {
    const videos = playlistVideos(playlist());
    if (sort() === "newest") videos.sort((a, b) => b.publishedOn.localeCompare(a.publishedOn));
    if (sort() === "title") videos.sort((a, b) => a.title.localeCompare(b.title, "ko"));
    return videos;
  };
  const watch = (index: number) =>
    ({ page: "watch", id: rows()[index].id, playlist: props.id }) as const;

  return (
    <Panel>
      <div class={styles.page}>
        <aside class={styles.hero}>
          <Thumbnail shape="hero" image={playlistVideos(playlist())[0].thumbnail} />
          <a class={styles.kind} href={href({ page: "playlists" })}>
            재생목록
          </a>
          <h1 class={styles.name}>{playlist().name}</h1>
          <p class={styles.count}>영상 {rows().length}개</p>
          <div class={styles.actions}>
            <Button variant="primary" icon="play" onClick={() => navigate(watch(0))}>
              모두 재생
            </Button>
            <Button
              icon="shuffle"
              onClick={() => navigate(watch(Math.floor(Math.random() * rows().length)))}
            >
              셔플
            </Button>
            <PlaylistMenu own={!playlist().channelId} variant="secondary" />
          </div>
        </aside>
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
          <ol class={styles.rows}>
            <For each={rows()}>
              {(video, index) => (
                <VideoRow
                  size="row"
                  lead={
                    <>
                      <Show when={sort() === "manual"}>
                        <Icon name="drag" />
                      </Show>
                      <span class={styles.number}>{index() + 1}</span>
                    </>
                  }
                  title={video.title}
                  href={href({ page: "watch", id: video.id, playlist: props.id })}
                  image={video.thumbnail}
                  dim={video.hidden}
                  meta={
                    <>
                      {findChannel(video.channelId).name}
                      <span>·</span>
                      {formatDay(video.publishedOn)}
                      <Show when={video.hidden}>
                        <span>·</span>
                        <Icon name="hide" size={13} />
                        숨김
                      </Show>
                    </>
                  }
                  menu={
                    <Menu
                      align="end"
                      trigger={(trigger) => (
                        <IconButton {...trigger} icon="moreVertical" label="영상 메뉴" size="sm" />
                      )}
                    >
                      <VideoMenuItems video={video}>
                        <MenuItem icon="close" onSelect={later}>
                          재생목록에서 빼기
                        </MenuItem>
                      </VideoMenuItems>
                    </Menu>
                  }
                />
              )}
            </For>
          </ol>
        </div>
      </div>
    </Panel>
  );
}
