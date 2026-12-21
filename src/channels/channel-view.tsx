import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, createSignal, For, Show, Switch, Match } from "solid-js";
import type {
  ChannelDetail,
  ChannelId,
  ChannelItemView,
  ConditionDto,
  ItemId,
} from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import type { Downloads } from "../downloads/downloads";
import { DownloadDialog } from "../downloads/download-dialog";
import type { PlansSource } from "../downloads/plans";
import type { LibrarySource } from "../library/source";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import { PostsTab } from "../posts/posts-tab";
import { Empty } from "../ui/components/empty";
import { LineTabs } from "../ui/components/line-tabs";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { Popover } from "../ui/components/popover";
import { StatusChip } from "../ui/components/status";
import { ChannelHeader } from "../ui/layout/channel-header";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import type { ChannelsSource, Scan } from "./source";
import { ChannelStatsTab } from "./channel-stats";
import { ItemCard } from "./item-card";
import { channelContext } from "../player/playlist/entries";
import { follow } from "../player/playlist/playlist";
import { TagMenu } from "../organize/tag-menu";
import { fold } from "../organize/fold";
import { builtInTags, distinct } from "../organize/tags";
import { RenameDialog } from "./rename-dialog";
import { LinkSourceDialog } from "./link-source-dialog";
import styles from "./channel-view.module.css";

export function ChannelView(props: {
  source: ChannelsSource;
  library: LibrarySource;
  downloads: Downloads;
  plans: PlansSource;
  /** Changes whenever a save ends. */
  revision: number;
  live: Live;
  channel: ChannelDetail;
  scan?: Scan;
  automation: boolean;
  onAutomation: () => void;
  onVisit: (id: ChannelId) => void;
}) {
  const [dialog, setDialog] = createSignal<"rename" | "link" | "download">();
  const [tab, setTab] = createSignal<"items" | "posts" | "statistics">("items");
  /** What a new condition starts from when the download dialog opens. */
  const [preset, setPreset] = createSignal<ConditionDto>();
  /** Counts closed download dialogs, which may have started saving posts. */
  const [closed, setClosed] = createSignal(0);
  const [problem, setProblem] = createSignal<string>();
  const saved = createMemo(() => props.channel.items.filter((item) => item.hasMedia).length);
  const linked = () => props.channel.sources.length > 0;
  const active = () => !!props.scan?.active;
  function visit(id: ChannelId) {
    setDialog(undefined);
    props.onVisit(id);
  }
  function run(task: Promise<void>) {
    setProblem(undefined);
    void task.catch((error) => setProblem(String(error)));
  }
  const refresh = () => run(props.source.refresh(props.channel.id, false));
  const open = (id: ItemId) => run(props.source.openItem(id));
  return (
    <div class={styles.view}>
      <ChannelHeader
        name={props.channel.name}
        meta={
          <>
            <span>항목 {props.channel.items.length}개</span>
            <Show when={saved()}>
              <span>·</span>
              <span>보존 {saved()}개</span>
            </Show>
            <span>·</span>
            <Show when={linked()} fallback={<span>로컬 채널</span>}>
              <Popover
                title="연결된 YouTube 소스"
                trigger={(trigger) => (
                  <button {...trigger} type="button" class={styles.sourcesButton}>
                    YouTube 소스 {props.channel.sources.length}개
                  </button>
                )}
              >
                <ul class={styles.sources}>
                  <For each={props.channel.sources}>{(source) => <li>{source.id}</li>}</For>
                </ul>
              </Popover>
              <span>·</span>
              <span>{props.channel.subscribed ? "구독 중" : "미구독"}</span>
            </Show>
          </>
        }
        actions={
          <>
            <Show when={linked()}>
              <Button
                icon="refresh"
                disabled={active()}
                aria-busy={active() ? "true" : undefined}
                onClick={refresh}
              >
                {active() ? "갱신 중" : "갱신"}
              </Button>
              <Button
                icon="download"
                onClick={() => {
                  setPreset(undefined);
                  setDialog("download");
                }}
              >
                다운로드
              </Button>
            </Show>
            <Menu
              trigger={(trigger) => (
                <IconButton {...trigger} icon="more" label="채널 메뉴" variant="secondary" />
              )}
            >
              <MenuItem icon="edit" onSelect={() => setDialog("rename")}>
                이름 변경
              </MenuItem>
              <MenuItem icon="link" onSelect={() => setDialog("link")}>
                YouTube 소스 연결
              </MenuItem>
              <MenuSeparator />
              <MenuItem
                icon={props.automation ? "pause" : "play"}
                onSelect={() => props.onAutomation()}
              >
                {props.automation ? "자동 갱신 끄기" : "자동 갱신 켜기"}
              </MenuItem>
            </Menu>
          </>
        }
      />
      <Show when={active() && props.scan?.full && props.channel.items.length > 0}>
        <div class={styles.progress} role="status">
          <StatusChip status="collecting" /> · 페이지 {props.scan?.pages} · 항목{" "}
          {props.scan?.observed}개 확인
        </div>
      </Show>
      <Show when={props.scan?.feedError}>
        {(message) => (
          <Alert tone="warning" title="RSS 피드를 읽지 못했어요">
            {message()} {active() ? "채널 탭에서 계속 수집하고 있어요." : ""}
          </Alert>
        )}
      </Show>
      <Show when={props.scan?.error}>
        {(message) => (
          <Alert tone="danger" title="채널을 갱신하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <Show when={problem()}>
        {(message) => (
          <Alert tone="danger" title="요청을 처리하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <Tabs
        value={tab()}
        onValueChange={(value) =>
          setTab(value === "posts" || value === "statistics" ? value : "items")
        }
      >
        <div class={styles.tabs}>
          <LineTabs
            label="채널 내용"
            tabs={[
              { value: "items", label: "항목" },
              { value: "posts", label: "게시글" },
              { value: "statistics", label: "통계" },
            ]}
          />
        </div>
        <TabsPanel value="items" class={styles.panel}>
          <ChannelItems
            channel={props.channel}
            source={props.source}
            downloads={props.downloads}
            live={props.live}
            active={active()}
            linked={linked()}
            onRefresh={refresh}
            onOpen={open}
          />
        </TabsPanel>
        <TabsPanel value="posts" class={styles.panel}>
          <Show when={tab() === "posts"}>
            <PostsTab
              channel={props.channel}
              source={props.source.posts}
              revision={props.revision + closed()}
              onCollect={() => {
                setPreset({ sources: null, kinds: ["posts"], words: [] });
                setDialog("download");
              }}
            />
          </Show>
        </TabsPanel>
        <TabsPanel value="statistics" class={styles.panel}>
          <Show when={tab() === "statistics"}>
            <ChannelStatsTab channel={props.channel.id} library={props.library} />
          </Show>
        </TabsPanel>
      </Tabs>
      <Show when={dialog() === "rename"}>
        <RenameDialog
          source={props.source}
          channel={props.channel}
          onClose={() => setDialog(undefined)}
          onSaved={() => visit(props.channel.id)}
        />
      </Show>
      <Show when={dialog() === "link"}>
        <LinkSourceDialog
          source={props.source}
          id={props.channel.id}
          onClose={() => setDialog(undefined)}
          onVisit={visit}
        />
      </Show>
      <Show when={dialog() === "download"}>
        <DownloadDialog
          channel={props.channel.id}
          source={props.plans}
          automation={props.automation}
          onAutomation={props.onAutomation}
          revision={props.revision}
          preset={preset()}
          onClose={() => {
            setDialog(undefined);
            setClosed((count) => count + 1);
          }}
        />
      </Show>
    </div>
  );
}

function ChannelItemsGrid(props: {
  name: string;
  items: ChannelItemView[];
  source: ChannelsSource;
  downloads: Downloads;
  live: Live;
  onOpen: (id: ItemId) => void;
}) {
  const context = () =>
    channelContext(
      props.name,
      props.items,
      (item) => isOpen(props.live.recording(item)),
      (item) => props.source.thumbnailUrl(item),
    );
  return (
    <VideoGrid>
      <For each={props.items} keyed={(item) => item.id}>
        {(item, index) => (
          <ItemCard
            item={item()}
            downloads={props.downloads}
            live={props.live}
            thumbnailUrl={(item) => props.source.thumbnailUrl(item)}
            onOpen={props.onOpen}
            onWatch={() => follow(context, index())}
          />
        )}
      </For>
    </VideoGrid>
  );
}

function ChannelItems(props: {
  channel: ChannelDetail;
  source: ChannelsSource;
  downloads: Downloads;
  live: Live;
  active: boolean;
  linked: boolean;
  onRefresh: () => void;
  onOpen: (id: ItemId) => void;
}) {
  const [chosen, setChosen] = createSignal<string>();
  const own = createMemo(() =>
    distinct(Object.values(props.channel.tags).flat())
      .filter((tag) => !builtInTags.includes(tag))
      .sort((a, b) => a.localeCompare(b)),
  );
  /** A tag that no item has any more narrows nothing. */
  const tag = createMemo(() =>
    [...builtInTags, ...own()].find((candidate) => candidate === chosen()),
  );
  const items = createMemo(() => {
    const wanted = tag();
    if (wanted === undefined) return props.channel.items;
    const has = (other: string) => fold(other) === fold(wanted);
    return props.channel.items.filter((item) => props.channel.tags[item.id]?.some(has));
  });
  return (
    <Switch>
      <Match when={!props.channel.items.length && props.active}>
        <VideoGridSkeleton label="항목 수집 중" />
      </Match>
      <Match when={!props.channel.items.length}>
        <Empty
          icon="film"
          title="아직 항목이 없어요"
          action={
            <Show when={props.linked}>
              <Button icon="refresh" onClick={() => props.onRefresh()}>
                갱신
              </Button>
            </Show>
          }
        >
          {props.linked
            ? "채널을 갱신해 새 항목을 확인해 보세요."
            : "파일을 가져오면 여기에 표시돼요."}
        </Empty>
      </Match>
      <Match when={true}>
        <div class={styles.filters}>
          <TagMenu own={own()} tag={tag()} onChange={setChosen} />
        </div>
        <Show
          when={items().length}
          fallback={
            <Empty
              icon="film"
              title="조건에 맞는 항목이 없어요"
              action={<Button onClick={() => setChosen(undefined)}>전체 보기</Button>}
            >
              다른 태그를 골라 보세요.
            </Empty>
          }
        >
          <ChannelItemsGrid
            name={props.channel.name}
            items={items()}
            source={props.source}
            downloads={props.downloads}
            live={props.live}
            onOpen={props.onOpen}
          />
        </Show>
      </Match>
    </Switch>
  );
}
