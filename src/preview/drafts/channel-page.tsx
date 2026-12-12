import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { LineTabs } from "../../ui/components/line-tabs";
import { Menu, MenuGroup, MenuItem, MenuSeparator } from "../../ui/components/menu";
import { ChannelHeader } from "../../ui/layout/channel-header";
import { Page, Panel } from "../../ui/layout/panel";
import { VideoGrid } from "../../ui/layout/video-grid";
import styles from "./channel-page.module.css";
import { CollectionSettings } from "./collection-settings";
import { posts, type Channel, type Video } from "./fixtures";
import { later } from "./later";
import { findChannel, library, removeChannel, tagsOf, takesPart } from "./library";
import { NotDesigned } from "./not-designed";
import { PlaylistCard } from "./playlist-card";
import { PostCard } from "./post-card";
import { channelTabs, navigate, type ChannelTab } from "./route";
import { VideoList } from "./video-list";

export function ChannelPage(props: { id: string; tab: ChannelTab }) {
  const channel = () => findChannel(props.id);
  // Also lists the videos of others that the channel takes part in.
  const videos = createMemo(() => library.videos.filter((video) => takesPart(video, props.id)));
  const lists = () => library.playlists.filter((playlist) => playlist.channelId === props.id);
  const ownPosts = () => posts.filter((post) => post.channelId === props.id);

  const list = (kind: Video["kind"], shape: "card" | "short") => (
    <VideoList
      channelId={props.id}
      videos={videos().filter((video) => video.kind === kind)}
      tags={kind === "short" ? [] : tagsOf(kind)}
      shape={shape}
    />
  );

  return (
    <Panel>
      <Page>
        <ChannelHeader
          name={channel().name}
          image={channel().image}
          meta={
            <>
              <span class={styles.handle}>{channel().handle}</span>
              <span>·</span>
              <span>영상 {videos().length}개</span>
              <span>·</span>
              <span>보존 {videos().filter((video) => video.savedOn).length}개</span>
            </>
          }
          actions={<Actions channel={channel()} videos={videos()} />}
        />
        <Tabs
          value={props.tab}
          onValueChange={(tab) =>
            navigate({ page: "channel", id: props.id, tab: tab as ChannelTab })
          }
        >
          <div class={styles.tabs}>
            <LineTabs label="채널 내용" tabs={[...channelTabs]} />
          </div>
          <TabsPanel value="videos">{list("video", "card")}</TabsPanel>
          <TabsPanel value="lives">{list("live", "card")}</TabsPanel>
          <TabsPanel value="shorts">
            <Show
              when={videos().some((video) => video.kind === "short")}
              fallback={
                <Empty icon="play" title="Shorts가 없어요">
                  이 채널이 Shorts를 올리면 여기에 나타나요.
                </Empty>
              }
            >
              {list("short", "short")}
            </Show>
          </TabsPanel>
          <TabsPanel value="playlists">
            <Show
              when={lists().length > 0}
              fallback={
                <Empty icon="playlist" title="재생목록이 없어요">
                  이 채널이 재생목록을 공개하면 여기에 나타나요.
                </Empty>
              }
            >
              <div class={styles.playlists}>
                <VideoGrid>
                  <For each={lists()}>{(playlist) => <PlaylistCard playlist={playlist} />}</For>
                </VideoGrid>
              </div>
            </Show>
          </TabsPanel>
          <TabsPanel value="posts">
            <Show
              when={ownPosts().length > 0}
              fallback={
                <Empty icon="fileText" title="게시글이 없어요">
                  이 채널이 게시글을 올리면 여기에 나타나요.
                </Empty>
              }
            >
              <ul class={styles.posts}>
                <For each={ownPosts()}>{(post) => <PostCard post={post} />}</For>
              </ul>
            </Show>
          </TabsPanel>
          <TabsPanel value="statistics">
            <NotDesigned icon="insights" />
          </TabsPanel>
        </Tabs>
      </Page>
    </Panel>
  );
}

function Actions(props: { channel: Channel; videos: Video[] }) {
  const saved = () => props.videos.filter((video) => video.savedOn).length;
  return (
    <>
      <Button
        icon="refresh"
        onClick={() => new Promise<void>((resolve) => setTimeout(resolve, 1500))}
      >
        갱신
      </Button>
      <CollectionSettings channel={props.channel} videos={props.videos} />
      <Menu
        trigger={(trigger) => (
          <IconButton {...trigger} icon="more" label="채널 메뉴" variant="secondary" />
        )}
      >
        <MenuGroup label={`영상 ${props.videos.length}개 중 ${saved()}개 수집`}>
          <MenuItem icon="youtube" onSelect={later}>
            YouTube에서 열기
          </MenuItem>
        </MenuGroup>
        <MenuSeparator />
        <MenuItem icon="trash" danger onSelect={() => void removeChannel(props.channel.id)}>
          채널 삭제
        </MenuItem>
      </Menu>
    </>
  );
}
