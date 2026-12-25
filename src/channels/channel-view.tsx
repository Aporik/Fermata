import type { JSX } from "@solidjs/web";
import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, createSignal, For, Match, Show, Switch, useContext } from "solid-js";
import type {
  ChannelDetail,
  ChannelId,
  ChannelSummary,
  ConditionDto,
  Tab,
} from "../desktop/bindings";
import { Button, ButtonPlace, IconButton } from "../ui/components/button";
import { Failed } from "../ui/components/failed";
import type { Downloads } from "../downloads/downloads";
import { DownloadDialog } from "../downloads/download-dialog";
import type { PlansSource } from "../downloads/plans";
import type { LibrarySource } from "../library/source";
import type { Live } from "../live/live";
import { SettingsContext, toControl } from "../settings/target";
import { ChannelMemoryTab, MemorySkeleton } from "../memory/channel-memory-tab";
import type { MemorySource } from "../memory/source";
import { confirm } from "../ui/components/dialog";
import { ChannelPlaylists } from "./channel-playlists";
import { PostsSkeleton } from "../posts/post-card";
import { PostsTab } from "../posts/posts-tab";
import { LineTabs } from "../ui/components/line-tabs";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { ChannelHeader, ChannelHeaderSkeleton } from "../ui/layout/channel-header";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import { Videos } from "../videos/video-actions";
import { toLink, type ChannelsSource, type Scan } from "./source";
import { ChannelAvatars } from "./channel-avatar";
import { ChannelStatsTab, StatsSkeleton } from "./channel-stats";
import { ChannelItems, ChannelItemsSkeleton } from "./channel-items";
import { RenameDialog } from "./rename-dialog";
import { LinkSourceDialog } from "./link-source-dialog";
import { channelHref, channelTabs, openTab, tabsOf, type ChannelTab } from "./route";
import styles from "./channel-view.module.css";

const itemTabs: Tab[] = ["videos", "live", "shorts"];

export function ChannelView(props: {
  source: ChannelsSource;
  library: LibrarySource;
  downloads: Downloads;
  plans: PlansSource;
  memory: MemorySource;
  /** Changes whenever a save ends. */
  revision: number;
  live: Live;
  channel: ChannelDetail;
  tab: ChannelTab;
  scan?: Scan;
  automation: boolean;
  onAutomation: () => void;
  onVisit: (id: ChannelId) => void;
}) {
  const [dialog, setDialog] = createSignal<"rename" | "link" | "download">();
  const avatars = useContext(ChannelAvatars);
  const settings = useContext(SettingsContext);
  /** What a new condition starts from when the download dialog opens. */
  const [preset, setPreset] = createSignal<ConditionDto>();
  /** Counts closed download dialogs, which may have started saving posts. */
  const [closed, setClosed] = createSignal(0);
  const [problem, setProblem] = createSignal<string>();
  const { hidden } = useContext(Videos);
  const listed = createMemo(() => props.channel.items.filter((item) => !hidden.has(item.id)));
  const saved = createMemo(() => listed().filter((item) => item.hasMedia).length);
  const linked = () => props.channel.sources.length > 0;
  const tab = createMemo(() => openTab(props.tab, !linked()));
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
  async function register() {
    const { id, name, sources } = props.channel;
    // The channel of an uploader goes by its ID until it is registered.
    const [found] = name === sources[0].id ? await props.source.find(name) : [];
    await props.source.register(
      found?.name ?? name,
      found ? toLink(found) : { source: sources[0], name: null, handle: null },
    );
    visit(id);
  }
  /** Whether unsubscribing may delete rules, batches or saves. */
  async function hasPlans() {
    const { id, items } = props.channel;
    // A save can wait after its rule is gone. Whether a person asked for it is not known here.
    const waits = items.some(
      (item) =>
        ["queued", "blocked", "retrying"].includes(props.downloads.status(item.id)?.state ?? "") ||
        props.live.recording(item.id)?.state === "waiting",
    );
    if (waits) return true;
    try {
      const plan = await props.plans.plan(id);
      return !!plan && plan.rules.length + plan.batches.length > 0;
    } catch {
      return true;
    }
  }
  async function remove() {
    const { id, name } = props.channel;
    const effects = [
      (await hasPlans()) && "자동 다운로드 규칙과 그 대기열도 지워요.",
      "저장한 파일과 기록은 남아요.",
    ];
    const agreed = await confirm({
      title: `${name} 채널을 삭제할까요?`,
      description: effects.filter(Boolean).join(" "),
      confirmLabel: "삭제",
      danger: true,
    });
    if (agreed) run(props.source.remove(id).then(() => visit(id)));
  }
  return (
    <div class={styles.view}>
      <ChannelHeader
        name={props.channel.name}
        image={avatars().get(props.channel.id)}
        meta={
          <>
            <span>영상 {listed().length}개</span>
            <Show when={saved()}>
              <span>·</span>
              <span>저장 {saved()}개</span>
            </Show>
            <Show when={!linked()}>
              <span>·</span>
              <span>로컬 채널</span>
            </Show>
          </>
        }
        actions={
          <>
            <Show when={linked()}>
              <Show when={!props.channel.subscribed}>
                <Button variant="primary" icon="add" onClick={() => run(register())}>
                  채널 추가
                </Button>
              </Show>
              <Button
                icon="refresh"
                disabled={active()}
                aria-busy={active() ? "true" : undefined}
                onClick={refresh}
              >
                갱신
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
                YouTube 채널 연결
              </MenuItem>
              <Show when={linked()}>
                <MenuItem
                  icon="settings"
                  onSelect={() => settings.open(toControl("setting-automation"))}
                >
                  자동 갱신 설정
                </MenuItem>
              </Show>
              <Show when={linked() && props.channel.subscribed}>
                <MenuSeparator />
                <MenuItem icon="close" danger onSelect={() => void remove()}>
                  채널 삭제
                </MenuItem>
              </Show>
            </Menu>
          </>
        }
      />
      <Show when={props.scan?.error}>
        {(message) => <Failed title="채널을 갱신하지 못했어요" error={message()} />}
      </Show>
      <Show when={problem()}>
        {(message) => <Failed title="요청을 처리하지 못했어요" error={message()} />}
      </Show>
      <ChannelTabs id={props.channel.id} tab={tab()} tabs={tabsOf(!linked())}>
        <For each={itemTabs}>
          {(kind) => (
            <TabsPanel value={kind}>
              <Show when={tab() === kind}>
                <ChannelItems
                  channel={props.channel}
                  tab={kind}
                  source={props.source}
                  downloads={props.downloads}
                  live={props.live}
                  collecting={active() && (!!props.scan?.full || !props.channel.items.length)}
                  onRefresh={refresh}
                />
              </Show>
            </TabsPanel>
          )}
        </For>
        <TabsPanel value="playlists" class={styles.panel}>
          <Show when={tab() === "playlists"}>
            <ChannelPlaylists
              channel={props.channel}
              library={props.library}
              revision={props.revision + closed()}
              onCollect={() => {
                setPreset(undefined);
                setDialog("download");
              }}
            />
          </Show>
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
        <TabsPanel value="memory" class={styles.panel}>
          <Show when={tab() === "memory"}>
            <ChannelMemoryTab channel={props.channel.id} source={props.memory} />
          </Show>
        </TabsPanel>
        <TabsPanel value="statistics" class={styles.panel}>
          <Show when={tab() === "statistics"}>
            <ChannelStatsTab channel={props.channel.id} library={props.library} />
          </Show>
        </TabsPanel>
      </ChannelTabs>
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

function ChannelTabs(props: {
  id: ChannelId;
  tab: ChannelTab;
  tabs: ReturnType<typeof tabsOf>;
  children: JSX.Element;
}) {
  return (
    <Tabs
      value={props.tab}
      onValueChange={(value) => {
        const tab = channelTabs.find((tab) => tab.value === value);
        if (tab) location.hash = channelHref(props.id, tab.value);
      }}
    >
      <div class={styles.tabs}>
        <LineTabs label="채널 내용" tabs={props.tabs} />
      </div>
      {props.children}
    </Tabs>
  );
}

/** Holds the place of a `ChannelView` while the channel is read. */
export function ChannelSkeleton(props: {
  id: ChannelId;
  tab: ChannelTab;
  /** What the list of channels says about it, once that is read. */
  known?: ChannelSummary;
}) {
  const avatars = useContext(ChannelAvatars);
  const linked = () => props.known?.sources.length !== 0;
  const tab = createMemo(() => openTab(props.tab, !linked()));
  const itemTab = () => itemTabs.find((kind) => kind === tab());
  /** Until the kind of channel is known, only the tabs that lead the row of both kinds. */
  const tabs = () => (props.known ? tabsOf(!linked()) : channelTabs.slice(0, itemTabs.length));
  return (
    <div class={styles.view}>
      <ChannelHeaderSkeleton
        name={props.known?.name}
        image={avatars().get(props.id)}
        actions={
          <>
            <Show when={linked()}>
              <Show when={props.known?.subscribed === false}>
                <ButtonPlace icon="add">채널 추가</ButtonPlace>
              </Show>
              <ButtonPlace icon="refresh">갱신</ButtonPlace>
              <ButtonPlace icon="download">다운로드</ButtonPlace>
            </Show>
            <ButtonPlace icon="more" />
          </>
        }
      />
      <ChannelTabs id={props.id} tab={tab()} tabs={tabs()}>
        <Show
          when={itemTab()}
          fallback={
            <div class={styles.panel}>
              <Switch>
                <Match when={tab() === "playlists"}>
                  <VideoGridSkeleton label="채널 불러오는 중" stack />
                </Match>
                <Match when={tab() === "posts"}>
                  <PostsSkeleton label="채널 불러오는 중" />
                </Match>
                <Match when={tab() === "memory"}>
                  <MemorySkeleton />
                </Match>
                <Match when={tab() === "statistics"}>
                  <StatsSkeleton />
                </Match>
              </Switch>
            </div>
          }
        >
          {(kind) => <ChannelItemsSkeleton tab={kind()} />}
        </Show>
      </ChannelTabs>
    </div>
  );
}
