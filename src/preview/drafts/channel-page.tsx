import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { confirm } from "../../ui/components/dialog";
import { Empty } from "../../ui/components/empty";
import { LineTabs } from "../../ui/components/line-tabs";
import { Menu, MenuItem, MenuSeparator } from "../../ui/components/menu";
import { Popover } from "../../ui/components/popover";
import { Select } from "../../ui/components/select";
import { Switch } from "../../ui/components/switch";
import { ChannelHeader } from "../../ui/layout/channel-header";
import { Page, Panel } from "../../ui/layout/panel";
import { VideoGrid } from "../../ui/layout/video-grid";
import styles from "./channel-page.module.css";
import { findChannel, playlists, videos, type Channel, type Video } from "./fixtures";
import { later } from "./later";
import { NotDesigned } from "./not-designed";
import { PlaylistCard } from "./playlist-card";
import { channelTabs, navigate, type ChannelTab } from "./route";
import { VideoList } from "./video-list";

export function ChannelPage(props: { id: string; tab: ChannelTab }) {
  const channel = () => findChannel(props.id);
  const own = () => videos.filter((video) => video.channelId === props.id);
  const ofKind = (kind: Video["kind"]) => own().filter((video) => video.kind === kind);
  const lists = () => playlists.filter((playlist) => playlist.channelId === props.id);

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
              <span>영상 {own().length}개</span>
              <span>·</span>
              <span>보존 {own().filter((video) => video.saved).length}개</span>
            </>
          }
          actions={<Actions channel={channel()} />}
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
          <TabsPanel value="videos">
            <VideoList videos={ofKind("video")} shape="card" />
          </TabsPanel>
          <TabsPanel value="lives">
            <VideoList videos={ofKind("live")} shape="card" />
          </TabsPanel>
          <TabsPanel value="shorts">
            <Show
              when={ofKind("short").length > 0}
              fallback={
                <Empty icon="play" title="Shorts가 없어요">
                  이 채널이 Shorts를 올리면 여기에 나타나요.
                </Empty>
              }
            >
              <VideoList videos={ofKind("short")} shape="short" />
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
            <Empty icon="fileText" title="게시글이 없어요">
              이 채널이 게시글을 올리면 여기에 나타나요.
            </Empty>
          </TabsPanel>
          <TabsPanel value="statistics">
            <NotDesigned icon="insights" />
          </TabsPanel>
        </Tabs>
      </Page>
    </Panel>
  );
}

const qualities = [
  { value: "best", label: "가장 좋은 화질" },
  { value: "1080", label: "1080p까지" },
  { value: "audio", label: "소리만" },
];

function Actions(props: { channel: Channel }) {
  const [automatic, setAutomatic] = createSignal(() => props.channel.automatic);
  const [quality, setQuality] = createSignal("best");

  async function ask() {
    const agreed = await confirm({
      title: "이 채널을 목록에서 뺄까요?",
      description: "보존한 영상은 그대로 남고, 새 영상만 더 가져오지 않아요.",
      confirmLabel: "빼기",
      danger: true,
    });
    if (agreed) later();
  }

  return (
    <>
      <Button icon="refresh" onClick={later}>
        갱신
      </Button>
      <Popover
        title="채널 관리"
        trigger={(trigger) => (
          <Button {...trigger} icon="manage">
            관리
          </Button>
        )}
      >
        <Switch label="자동 보존" checked={automatic()} onChange={setAutomatic} />
        <Select label="화질" value={quality()} options={qualities} onChange={setQuality} />
      </Popover>
      <Menu
        trigger={(trigger) => (
          <IconButton {...trigger} icon="more" label="채널 메뉴" variant="secondary" />
        )}
      >
        <MenuItem icon="folder" onSelect={later}>
          탐색기에서 열기
        </MenuItem>
        <MenuItem icon="youtube" onSelect={later}>
          YouTube에서 열기
        </MenuItem>
        <MenuSeparator />
        <MenuItem icon="trash" danger onSelect={ask}>
          목록에서 빼기
        </MenuItem>
      </Menu>
    </>
  );
}
