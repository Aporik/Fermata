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
import type {
  ChannelId,
  CollectionId,
  ItemId,
  PlaylistId,
  ScanEventDto,
} from "../desktop/bindings";
import { DownloadsScreen } from "../downloads/downloads-screen";
import { Singing, SingingDialog, type Request } from "../downloads/singing";
import { Transcripts } from "../downloads/transcripts";
import { createDownloads } from "../downloads/downloads";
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
import { CollectionsScreen } from "../organize/collections-screen";
import { FavoritesScreen } from "../organize/favorites-screen";
import { NewCollectionDialog } from "../organize/new-collection";
import { createOrganizer, Organize, type Organizer } from "../organize/organizer";
import type { OrganizeSource } from "../organize/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Page, Panel } from "../ui/layout/panel";
import { NavItem, NavSection, Shell } from "../ui/layout/shell";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import { MultiviewScreen } from "../player/multiview/multiview-screen";
import { multiview } from "../player/multiview/multiview";
import { PlayerScreen } from "../player/player-screen";
import { arrive, playingEntry, playlist } from "../player/playlist/playlist";
import { PlaylistScreen } from "../playlists/playlist-screen";
import { PlaylistsScreen } from "../playlists/playlists-screen";
import { SongScreen } from "../songs/song-screen";
import { ChannelsList } from "./channels-list";
import { ChannelView } from "./channel-view";
import { RegisterChannelDialog } from "./register-dialog";
import type { ChannelsSource, Scan } from "./source";
import styles from "./channels-app.module.css";

type Route =
  | { kind: "channels" }
  | { kind: "channel"; id: ChannelId }
  | { kind: "feed" }
  | { kind: "import" }
  | { kind: "library"; songs?: string }
  | { kind: "song"; key: string }
  | { kind: "insights" }
  | { kind: "favorites" }
  | { kind: "collections" }
  | { kind: "collection"; id: CollectionId }
  | { kind: "playlists" }
  | { kind: "playlist"; id: PlaylistId }
  | { kind: "downloads" }
  | { kind: "settings" }
  | { kind: "account" }
  | {
      kind: "play";
      item: ItemId;
      start?: number;
      online: boolean;
      /** A transcript source to open `타임라인` on, with the hit's next row when `joined`. */
      transcript?: { source: string; joined: boolean };
      overview: boolean;
    }
  | { kind: "listen" }
  | { kind: "multiview" };
function routeFromHash(initial?: ChannelId): Route {
  const hash = location.hash;
  if (hash === "#feed") return { kind: "feed" };
  if (hash === "#import") return { kind: "import" };
  if (hash === "#library") return { kind: "library" };
  const songs = hash.match(/^#library\/songs\/(.*)$/)?.[1];
  if (songs !== undefined) return { kind: "library", songs: decodeURIComponent(songs) };
  const song = hash.match(/^#songs\/(.+)$/)?.[1];
  if (song !== undefined) return { kind: "song", key: decodeURIComponent(song) };
  if (hash === "#insights") return { kind: "insights" };
  if (hash === "#favorites") return { kind: "favorites" };
  if (hash === "#collections") return { kind: "collections" };
  const collection = hash.match(/^#collection\/([\w-]+)$/)?.[1];
  if (collection) return { kind: "collection", id: collection };
  if (hash === "#playlists") return { kind: "playlists" };
  const playlist = hash.match(/^#playlist\/([\w-]+)$/)?.[1];
  if (playlist) return { kind: "playlist", id: playlist };
  if (hash === "#downloads") return { kind: "downloads" };
  if (hash === "#settings") return { kind: "settings" };
  if (hash === "#account") return { kind: "account" };
  if (hash === "#multiview") return { kind: "multiview" };
  if (hash === "#listen") return { kind: "listen" };
  const play = hash.match(
    /^#play\/([\w-]+)(\/online)?(?:@(\d+(?:\.\d+)?))?(?:\/transcript\/([^/]+)(\/joined)?|(\/overview))?$/,
  );
  if (play?.[1])
    return {
      kind: "play",
      item: play[1] as ItemId,
      online: play[2] !== undefined,
      start: play[3] === undefined ? undefined : Number(play[3]),
      transcript:
        play[4] === undefined
          ? undefined
          : { source: decodeURIComponent(play[4]), joined: play[5] !== undefined },
      overview: play[6] !== undefined,
    };
  const id = hash ? hash.match(/^#channel\/([\w-]+)$/)?.[1] : initial;
  return id ? { kind: "channel", id } : { kind: "channels" };
}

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
  /** Opens the folder of the diagnostic log. */
  openLogs: () => Promise<void>;
  initialChannel?: ChannelId;
}) {
  const connection = useContext(ArchiveConnected);
  const [route, setRoute] = createSignal<Route>(routeFromHash(props.initialChannel));
  const [registering, setRegistering] = createSignal(false);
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
   * What Watch plays: the playlist's occurrence while one plays, which moves before the route
   * follows it, else the route's item. A new turn plays the same item again from the start.
   */
  const watching = createMemo(
    () => {
      const page = route();
      if (page.kind !== "play") return undefined;
      const list = playlist();
      const queued = list && playingEntry(list);
      return queued
        ? { item: queued.play.item, online: queued.play.online, turn: list.turn }
        : { item: page.item, online: page.online, turn: undefined };
    },
    { equals: (a, b) => a?.item === b?.item && a?.turn === b?.turn },
  );
  /** The route's asks, which hold only for the item it names. */
  const asked = createMemo(() => {
    const page = route();
    return page.kind === "play" && page.item === watching()?.item ? page : undefined;
  });
  const playOnline = createMemo(() => {
    const shown = watching();
    if (shown?.turn !== undefined) return shown.online;
    const page = route();
    return page.kind === "play" && page.online;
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
    onSaved: () => {
      setSaves((count) => count + 1);
      reload();
      live.reload();
    },
    onError: fail,
  });
  const live = createLive({
    source: () => props.live,
    onRecording: (item) => downloads.forget(item),
    onCapturing: () => reload(),
    onEnded: () => reload(),
    onError: fail,
  });
  const ytDlp = createYtDlp({ source: () => props.ytDlpSource });
  const organizer = createOrganizer({ source: () => props.organize });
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
    function navigate() {
      const next = routeFromHash(props.initialChannel);
      arrive(next.kind === "play" ? { item: next.item, online: next.online } : undefined);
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
    <ItemActions source={props.downloads} organizer={organizer}>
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
              label="즐겨찾기"
              icon="favorite"
              href="#favorites"
              current={route().kind === "favorites"}
            />
            <NavItem
              label="재생목록"
              icon="playlist"
              href="#playlists"
              current={route().kind === "playlists" || route().kind === "playlist"}
            />
            <NavSection
              label="컬렉션"
              href="#collections"
              compactIcon="collection"
              current={route().kind === "collections" || route().kind === "collection"}
            >
              <For each={organizer.collections()} keyed={(collection) => collection.id}>
                {(collection) => (
                  <NavItem
                    label={collection().name}
                    icon="collection"
                    count={collection().items.length}
                    href={`#collection/${collection().id}`}
                    current={shownCollection() === collection().id}
                  />
                )}
              </For>
              <NavItem label="새 컬렉션" icon="add" onClick={() => organizer.askForName([])} />
            </NavSection>
            <NavSection label="채널" href="#channels">
              <Errored fallback={() => null}>
                <Loading fallback={null}>
                  <For each={list()} keyed={(channel) => channel.id}>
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
                </Loading>
              </Errored>
              <NavItem label="채널 추가" icon="add" onClick={add} />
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
            open={(item) => props.channels.openItem(item)}
            automation={automation()}
            onAutomation={toggleAutomation}
          />
        </Show>
        <Show when={watching()} keyed>
          {(shown) => (
            <PlayerScreen
              item={shown.item}
              queued={shown.turn}
              start={asked()?.start}
              online={playOnline()}
              transcript={asked()?.transcript}
              overview={asked()?.overview}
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
        <Show when={route().kind === "favorites"}>
          <FavoritesScreen organizer={organizer} library={props.library} />
        </Show>
        <Show when={route().kind === "collections"}>
          <CollectionsScreen organizer={organizer} library={props.library} />
        </Show>
        <Show when={shownCollection()} keyed>
          {(id) => <CollectionScreen organizer={organizer} library={props.library} id={id} />}
        </Show>
        <Show when={route().kind === "playlists"}>
          <PlaylistsScreen library={props.library} />
        </Show>
        <Show when={shownPlaylist()} keyed>
          {(id) => <PlaylistScreen library={props.library} id={id} />}
        </Show>
        <Show when={route().kind === "downloads"}>
          <DownloadsScreen
            downloads={downloads}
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
  children: JSX.Element;
}) {
  const [request, setRequest] = createSignal<Request>();
  return (
    <Organize value={props.organizer}>
      <Singing value={setRequest}>
        <Transcripts value={props.source}>{props.children}</Transcripts>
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
