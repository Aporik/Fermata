import type { JSX } from "@solidjs/web";
import {
  createMemo,
  createSignal,
  createStore,
  Errored,
  For,
  Loading,
  onSettled,
  refresh,
  Show,
  useContext,
} from "solid-js";
import { AccountScreen } from "../account/account-screen";
import type { AccountSource } from "../account/source";
import type { ChannelId, ScanEventDto } from "../desktop/bindings";
import { DownloadsScreen } from "../downloads/downloads-screen";
import { Singing, SingingDialog, type Request } from "../downloads/singing";
import { Transcripts } from "../downloads/transcripts";
import { createDownloads } from "../downloads/downloads";
import { itemStep } from "../downloads/step";
import type { PlansSource } from "../downloads/plans";
import { FeedScreen } from "../feed/feed-screen";
import type { DownloadsSource } from "../downloads/source";
import { ImportScreen } from "../import/import-screen";
import { InsightsScreen } from "../insights/insights-screen";
import type { ImportSource } from "../import/import-source";
import { LibraryScreen } from "../library/library-screen";
import { ListenScreen } from "../listen/listen-screen";
import { queue } from "../listen/queue";
import { createLive } from "../live/live";
import type { LiveSource } from "../live/source";
import { ArchiveConnected } from "../onboarding/connection";
import type { LibrarySource } from "../library/source";
import { SettingsScreen } from "../settings/settings-screen";
import type { YtDlpSource } from "../settings/source";
import { createYtDlp } from "../settings/yt-dlp";
import { CollectionScreen } from "../organize/collection-screen";
import { NewCollectionDialog } from "../organize/new-collection";
import { createOrganizer, Organize, type Organizer } from "../organize/organizer";
import { RecordsScreen } from "../organize/records-screen";
import type { OrganizeSource } from "../organize/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Page, Panel } from "../ui/layout/panel";
import { NavItem, NavSection, Shell } from "../ui/layout/shell";
import { Videos, type VideoActions } from "../videos/video-actions";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import { MultiviewScreen } from "../player/multiview/multiview-screen";
import { multiview } from "../player/multiview/multiview";
import { PlayerScreen } from "../player/player-screen";
import { arrive, playingEntry, playlist } from "../player/playlist/playlist";
import type { TranslationSource } from "../player/translation/source";
import {
  createTranslation,
  TranslationContext,
  type Translation,
} from "../player/translation/translation";
import { PlaylistScreen } from "../playlists/playlist-screen";
import { PlaylistsScreen } from "../playlists/playlists-screen";
import { SongScreen } from "../songs/song-screen";
import { ChannelsList } from "./channels-list";
import { ChannelView } from "./channel-view";
import { RegisterChannelDialog } from "./register-dialog";
import { routeFromHash, type Route } from "./route";
import type { ChannelsSource, Scan } from "./source";
import styles from "./channels-app.module.css";

/** How many channels the sidebar lists before the person asks for the rest. */
const NAV_CHANNELS = 7;

function started(full = true): Scan {
  return { active: true, full, pages: 0, observed: 0, created: 0, feedError: null, error: null };
}

type ChannelScans = { continuing: boolean; sources: Record<string, Scan> };

function aggregate(channel: ChannelScans): Scan {
  const sources = Object.values(channel.sources);
  return {
    active: channel.continuing || sources.some((scan) => scan.active),
    full: sources.some((scan) => scan.full),
    pages: sources.reduce((sum, scan) => sum + scan.pages, 0),
    observed: sources.reduce((sum, scan) => sum + scan.observed, 0),
    created: sources.reduce((sum, scan) => sum + scan.created, 0),
    feedError:
      sources
        .map((scan) => scan.feedError)
        .filter(Boolean)
        .join(" · ") || null,
    error:
      sources
        .map((scan) => scan.error)
        .filter(Boolean)
        .join(" · ") || null,
  };
}

export function ChannelsApp(props: {
  channels: ChannelsSource;
  imports: ImportSource;
  library: LibrarySource;
  downloads: DownloadsSource;
  plans: PlansSource;
  ytDlpSource: YtDlpSource;
  live: LiveSource;
  account: AccountSource;
  organize: OrganizeSource;
  translation: TranslationSource;
  /** Opens the folder of the diagnostic log. */
  openLogs: () => Promise<void>;
  initialChannel?: ChannelId;
}) {
  const connection = useContext(ArchiveConnected);
  const [route, setRoute] = createSignal<Route>(routeFromHash(location.hash, props.initialChannel));
  const [registering, setRegistering] = createSignal(false);
  const [allChannels, setAllChannels] = createSignal(false);
  const [importActive, setImportActive] = createSignal(false);
  const [automation, setAutomation] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [saves, setSaves] = createSignal(0);
  const [byChannel, setScans] = createStore<Record<string, ChannelScans>>({});
  const scans = createMemo(() =>
    Object.fromEntries(Object.entries(byChannel).map(([id, channel]) => [id, aggregate(channel)])),
  );
  const current = createMemo(() => {
    const page = route();
    return page.kind === "channel" ? page.id : undefined;
  });
  /**
   * What Watch plays: the playlist's occurrence, which moves before the route follows it. A new
   * turn plays the same item again from the start.
   */
  const watching = createMemo(
    () => {
      const page = route();
      if (page.kind !== "play") return undefined;
      const list = playlist();
      const playing = list && playingEntry(list);
      return playing && { ...playing.play, turn: list.turn };
    },
    { equals: (a, b) => a?.item === b?.item && a?.turn === b?.turn },
  );
  /** The route's asks, which hold only for the item it names. */
  const asked = createMemo(() => {
    const page = route();
    return page.kind === "play" && page.item === watching()?.item ? page : undefined;
  });
  const songSearch = createMemo(() => {
    const page = route();
    return page.kind === "library" ? page.songs : undefined;
  });
  const shownSong = createMemo(() => {
    const page = route();
    return page.kind === "song" ? page.key : undefined;
  });
  const list = createMemo(() => props.channels.list());
  const detail = createMemo(() => {
    const id = current();
    return id ? props.channels.get(id) : undefined;
  });
  const feed = createMemo(() => (route().kind === "feed" ? props.channels.feed() : []));
  const fail = (error: unknown) => setProblem(String(error));
  const downloads = createDownloads({
    source: () => props.downloads,
    onSaved: (item) => {
      setSaves((count) => count + 1);
      live.leaveToSave(item);
      reload();
      live.reload();
    },
    onError: fail,
  });
  const live = createLive({
    source: () => props.live,
    onRecording: (item) => downloads.forget(item),
    onCapturing: () => reload(),
    onEnded: (item) => {
      downloads.resume(item, () => live.leaveToSave(item));
      reload();
    },
    onError: fail,
  });
  const videos: VideoActions = {
    downloads,
    live,
    open: (item) => props.library.open(item),
    reveal: (item) => props.library.reveal(item),
    browse: (video) => props.channels.player.online.browse(video),
  };
  const ytDlp = createYtDlp({ source: () => props.ytDlpSource });
  const organizer = createOrganizer({ source: () => props.organize });
  const translation = createTranslation({ source: () => props.translation });
  const shownCollection = createMemo(() => {
    const page = route();
    return page.kind === "collection" ? page.id : undefined;
  });
  const shownPlaylist = createMemo(() => {
    const page = route();
    return page.kind === "playlist" ? page.id : undefined;
  });
  function reload(id?: ChannelId) {
    void refresh(list);
    if (route().kind === "feed") void refresh(feed);
    if (current() && (!id || current() === id)) void refresh(detail);
  }
  function visit(id: ChannelId) {
    setRegistering(false);
    reload(id);
    location.hash = `channel/${id}`;
  }
  function receive(event: ScanEventDto) {
    const id = event.channelId;
    if (event.state === "discovered") {
      reload(id);
      return;
    }
    setScans((draft) => {
      const key = `${event.source.provider}:${event.source.id}`;
      const channel = (draft[id] ??= { continuing: false, sources: {} });
      if (event.state === "started") {
        if (!channel.continuing && !Object.values(channel.sources).some((scan) => scan.active))
          channel.sources = {};
        channel.sources[key] = started(event.full);
        channel.continuing = false;
        return;
      }
      const scan = (channel.sources[key] ??= started());
      if (event.state === "progress") {
        channel.continuing = false;
        scan.active = true;
        scan.pages = event.pages;
        scan.observed += event.observed;
        scan.created += event.created;
        scan.feedError = event.feedError ?? scan.feedError;
      } else {
        channel.continuing = event.continuing;
        scan.active = false;
        if (event.state === "failed") scan.error = event.error;
      }
    });
    if (
      event.state === "finished" ||
      event.state === "failed" ||
      (event.state === "progress" && (event.created || event.updated))
    )
      reload(id);
  }
  onSettled(() => {
    let disposed = false;
    function arriveAt(next: Route) {
      arrive(next.kind === "play" ? { item: next.item, online: next.online } : undefined);
    }
    function navigate() {
      const next = routeFromHash(location.hash, props.initialChannel);
      arriveAt(next);
      setRoute(next);
      setRegistering(false);
      live.reload();
    }
    async function launch() {
      await props.channels.subscribeEvents((event) => {
        if (!disposed) receive(event);
      });
      const status = await props.channels.refreshStatus();
      if (disposed) return;
      setAutomation(status.automation);
      setScans((draft) => {
        for (const id of status.active) draft[id] ??= { continuing: true, sources: {} };
      });
    }
    window.addEventListener("hashchange", navigate);
    arriveAt(routeFromHash(location.hash, props.initialChannel));
    void launch().catch(fail);
    void organizer.load().catch(fail);
    return () => {
      disposed = true;
      window.removeEventListener("hashchange", navigate);
    };
  });
  const add = () => setRegistering(true);
  const toggleAutomation = () => {
    void props.channels.setAutomation(!automation()).then(setAutomation).catch(fail);
  };
  return (
    <ItemActions
      source={props.downloads}
      organizer={organizer}
      translation={translation}
      videos={videos}
    >
      <Shell
        homeHref="#channels"
        compact={route().kind === "play" || route().kind === "multiview"}
        search={null}
        sidebarFooter={
          <>
            <Show when={!connection.connected()}>
              <Alert
                tone="warning"
                title="아카이브 연결이 끊겼어요"
                action={
                  <Button
                    icon="folder"
                    onClick={() =>
                      void connection
                        .relocate()
                        .catch((error: unknown) => setProblem(String(error)))
                    }
                  >
                    다른 폴더 선택
                  </Button>
                }
              >
                둘러보기만 할 수 있어요. 다시 연결하면 수집과 저장을 이어 가요. 아카이브를 옮겼다면
                옮긴 폴더를 선택하세요.
              </Alert>
            </Show>
            <NavItem
              label="YouTube 계정"
              icon="youtube"
              href="#account"
              current={route().kind === "account"}
            />
            <NavItem
              label="다운로드"
              icon="download"
              href="#downloads"
              current={route().kind === "downloads"}
            />
            <NavItem
              label="파일 가져오기"
              icon="folder"
              href="#import"
              current={route().kind === "import"}
            />
            <NavItem
              label="설정"
              icon="settings"
              href="#settings"
              current={route().kind === "settings"}
            />
          </>
        }
        sidebar={
          <>
            <NavItem label="새 항목" icon="feed" href="#feed" current={route().kind === "feed"} />
            <Show when={queue()}>
              <NavItem
                label="노래 모드"
                icon="music"
                href="#listen"
                current={route().kind === "listen"}
              />
            </Show>
            <NavItem
              label="멀티뷰"
              icon="multiview"
              href="#multiview"
              count={multiview.entries().length}
              current={route().kind === "multiview"}
            />
            <NavItem
              label="검색"
              icon="search"
              href="#library"
              current={route().kind === "library"}
            />
            <NavItem
              label="인사이트"
              icon="insights"
              href="#insights"
              current={route().kind === "insights" || route().kind === "song"}
            />
            <NavItem
              label="내 기록"
              icon="bookmark"
              href="#records"
              current={route().kind === "records"}
            />
            <NavSection label="채널" href="#channels">
              <Errored fallback={() => null}>
                <Loading fallback={null}>
                  <For
                    each={allChannels() ? list() : list().slice(0, NAV_CHANNELS)}
                    keyed={(channel) => channel.id}
                  >
                    {(channel) => (
                      <NavItem
                        label={channel().name}
                        avatar={{}}
                        count={channel().itemCount}
                        status={scans()[channel().id]?.active ? "collecting" : undefined}
                        href={`#channel/${channel().id}`}
                        current={current() === channel().id}
                      />
                    )}
                  </For>
                  <Show when={list().length > NAV_CHANNELS}>
                    <NavItem
                      label={allChannels() ? "접기" : "더 보기"}
                      icon="more"
                      onClick={() => setAllChannels((all) => !all)}
                    />
                  </Show>
                </Loading>
              </Errored>
              <NavItem label="채널 추가" icon="add" onClick={add} />
            </NavSection>
            <NavSection
              label="재생목록"
              href="#playlists"
              compactIcon="playlist"
              current={["playlists", "playlist", "collection"].includes(route().kind)}
            >
              <For each={organizer.collections()} keyed={(collection) => collection.id}>
                {(collection) => (
                  <NavItem
                    label={collection().name}
                    icon="playlist"
                    href={`#collection/${collection().id}`}
                    current={shownCollection() === collection().id}
                  />
                )}
              </For>
            </NavSection>
          </>
        }
      >
        <Show when={route().kind === "feed"}>
          <FeedScreen
            items={feed()}
            downloads={downloads}
            live={live}
            thumbnailUrl={(item) => props.channels.thumbnailUrl(item)}
            automation={automation()}
            onAutomation={toggleAutomation}
          />
        </Show>
        <Show when={watching()} keyed>
          {(shown) => (
            <PlayerScreen
              item={shown.item}
              capture={live.recording(shown.item)}
              step={itemStep(downloads, live, shown.item)}
              turn={shown.turn}
              start={asked()?.start}
              online={shown.online}
              version={asked()?.version}
              transcript={asked()?.transcript}
              overview={asked()?.overview}
              notes={asked()?.notes}
              source={props.channels.player}
              organizer={organizer}
            />
          )}
        </Show>
        <Show when={route().kind === "listen"}>
          <ListenScreen source={props.channels.player} />
        </Show>
        <Show when={route().kind === "multiview"}>
          <MultiviewScreen source={props.channels.player} library={props.library} />
        </Show>
        <Show when={route().kind === "library"}>
          <LibraryScreen source={props.library} songs={songSearch()} />
        </Show>
        <Show when={shownSong()} keyed>
          {(key) => (
            <SongScreen songKey={key} library={props.library} player={props.channels.player} />
          )}
        </Show>
        <Show when={route().kind === "insights"}>
          <InsightsScreen library={props.library} />
        </Show>
        <Show when={route().kind === "records"}>
          <RecordsScreen
            organizer={organizer}
            library={props.library}
            player={props.channels.player}
          />
        </Show>
        <Show when={shownCollection()} keyed>
          {(id) => <CollectionScreen organizer={organizer} library={props.library} id={id} />}
        </Show>
        <Show when={route().kind === "playlists"}>
          <PlaylistsScreen organizer={organizer} library={props.library} />
        </Show>
        <Show when={shownPlaylist()} keyed>
          {(id) => <PlaylistScreen library={props.library} id={id} />}
        </Show>
        <Show when={route().kind === "downloads"}>
          <DownloadsScreen
            downloads={downloads}
            live={live}
            source={props.downloads}
            organize={props.organize}
          />
        </Show>
        <Show when={route().kind === "settings"}>
          <SettingsScreen
            downloads={props.downloads}
            ytDlp={ytDlp}
            trash={props.live}
            onTrashChanged={() => live.reload()}
            openLogs={props.openLogs}
          />
        </Show>
        <Show when={route().kind === "account"}>
          <AccountScreen source={props.account} />
        </Show>
        <Show when={route().kind === "channels" || route().kind === "channel"}>
          <Panel>
            <Page>
              <Show when={problem()}>
                {(message) => (
                  <div class={styles.problem}>
                    <Alert
                      tone="danger"
                      title="요청을 처리하지 못했어요"
                      action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
                    >
                      {message()}
                    </Alert>
                  </div>
                )}
              </Show>
              <Errored
                fallback={(error, retry) => (
                  <Alert
                    tone="danger"
                    title="채널을 불러오지 못했어요"
                    action={<Button onClick={retry}>다시 시도</Button>}
                  >
                    {String(error())}
                  </Alert>
                )}
              >
                <Loading on={current()} fallback={<VideoGridSkeleton label="채널 불러오는 중" />}>
                  <Show
                    when={current()}
                    keyed
                    fallback={<ChannelsList channels={list()} scans={scans()} onAdd={add} />}
                  >
                    {(id) => (
                      <Show when={detail()}>
                        {(channel) => (
                          <ChannelView
                            source={props.channels}
                            library={props.library}
                            downloads={downloads}
                            plans={props.plans}
                            revision={saves()}
                            live={live}
                            channel={channel()}
                            scan={scans()[id]}
                            automation={automation()}
                            onAutomation={toggleAutomation}
                            onVisit={visit}
                          />
                        )}
                      </Show>
                    )}
                  </Show>
                </Loading>
              </Errored>
            </Page>
          </Panel>
        </Show>
        <Show when={route().kind === "import" || importActive()}>
          <div class={styles.import} hidden={route().kind !== "import"}>
            <ImportScreen
              active={route().kind === "import"}
              source={props.imports}
              onActiveChange={setImportActive}
              onImported={() => reload()}
            />
          </div>
        </Show>
      </Shell>
      <Show when={registering()}>
        <RegisterChannelDialog
          source={props.channels}
          plans={props.plans}
          scans={scans()}
          automation={automation()}
          onAutomation={toggleAutomation}
          onClose={() => setRegistering(false)}
          onVisit={visit}
        />
      </Show>
      <NewCollectionDialog organizer={organizer} />
    </ItemActions>
  );
}

function ItemActions(props: {
  source: DownloadsSource;
  organizer: Organizer;
  translation: Translation;
  videos: VideoActions;
  children: JSX.Element;
}) {
  const [request, setRequest] = createSignal<Request>();
  return (
    <Organize value={props.organizer}>
      <Singing value={setRequest}>
        <Transcripts value={props.source}>
          <TranslationContext value={props.translation}>
            <Videos value={props.videos}>{props.children}</Videos>
          </TranslationContext>
        </Transcripts>
        <Show when={request()} keyed>
          {(input) => (
            <SingingDialog
              request={input}
              source={props.source}
              close={() => setRequest(undefined)}
            />
          )}
        </Show>
      </Singing>
    </Organize>
  );
}
