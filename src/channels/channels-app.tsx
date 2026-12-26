import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  flush,
  createSignal,
  Errored,
  For,
  Loading,
  onFlush,
  onSettled,
  refresh,
  Show,
  useContext,
} from "solid-js";
import { createAccount } from "../account/account";
import type { AccountSource } from "../account/source";
import type { ChannelId, ScanEventDto } from "../desktop/bindings";
import { DownloadsScreen } from "../downloads/downloads-screen";
import { Singing, SingingDialog, type Request } from "../downloads/singing";
import { Transcripts } from "../downloads/transcripts";
import { createDownloads } from "../downloads/downloads";
import { createWork } from "../downloads/create-work";
import { itemStep } from "../downloads/step";
import { badgeOf } from "../downloads/work";
import type { PlansSource } from "../downloads/plans";
import { HomeScreen } from "../home/home-screen";
import type { DownloadsSource } from "../downloads/source";
import { ImportScreen } from "../import/import-screen";
import type { ImportSource } from "../import/import-source";
import { LibraryScreen } from "../library/library-screen";
import { searchFromHash, searchHref, type Search } from "../library/search";
import { SearchBox } from "../library/search-box";
import { ListenScreen } from "../listen/listen-screen";
import { createLive } from "../live/live";
import type { LiveSource } from "../live/source";
import { ArchiveConnected } from "../onboarding/connection";
import type { LibrarySource } from "../library/source";
import type { MemorySource } from "../memory/source";
import { createProblems, problemBadge, problemWords } from "../settings/problems";
import { SETTINGS_ENTRY, SettingsWindow } from "../settings/settings-window";
import type { YtDlpSource } from "../settings/source";
import { createSettings, type Settings, SettingsContext } from "../settings/target";
import { createYtDlp } from "../settings/yt-dlp";
import { CollectionScreen } from "../organize/collection-screen";
import { NewCollectionDialog } from "../organize/new-collection";
import { createOrganizer, Organize, type Organizer } from "../organize/organizer";
import { RecordsScreen } from "../records/records-screen";
import type { OrganizeSource } from "../organize/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { toastError } from "../ui/components/error-text";
import { Failed } from "../ui/components/failed";
import { Page, Panel } from "../ui/layout/panel";
import { NavItem, NavNotice, NavSection, NavSkeleton, Shell } from "../ui/layout/shell";
import { createDeletion } from "../videos/deletion";
import { createHidden } from "../videos/hidden";
import { Videos, type VideoActions } from "../videos/video-actions";
import { MultiviewScreen } from "../player/multiview/multiview-screen";
import { multiview } from "../player/multiview/multiview";
import { PlayerScreen } from "../player/player-screen";
import { WatchBoundary } from "../player/watch-layout";
import { arrive, playingEntry, playlist } from "../player/playlist/playlist";
import type { TranslationSource } from "../player/translation/source";
import {
  createTranslation,
  TranslationContext,
  type Translation,
} from "../player/translation/translation";
import { PlaylistScreen } from "../playlists/playlist-screen";
import { PlaylistsScreen } from "../playlists/playlists-screen";
import { ShortsScreen } from "../shorts/shorts-screen";
import { SongScreen } from "../songs/song-screen";
import { ChannelsList, ChannelsSkeleton } from "./channels-list";
import { ChannelAvatars } from "./channel-avatar";
import { ChannelSkeleton, ChannelView } from "./channel-view";
import { RegisterChannelDialog } from "./register-dialog";
import { createReloads } from "./reloads";
import { pageOf, routeFromHash, type Route } from "./route";
import { createScans } from "./scans";
import type { ChannelsSource } from "./source";
import { changePage } from "../ui/page-change";
import styles from "./channels-app.module.css";

/** How many channels the sidebar lists before the person asks for the rest. */
const NAV_CHANNELS = 7;

export function ChannelsApp(props: {
  channels: ChannelsSource;
  imports: ImportSource;
  library: LibrarySource;
  downloads: DownloadsSource;
  plans: PlansSource;
  memory: MemorySource;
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
  /** Where a page change leads while the page a person leaves still shows. */
  const [heading, setHeading] = createSignal<Route>();
  /** What the sidebar marks, which answers a click at once. */
  const place = () => heading() ?? route();
  const [registering, setRegistering] = createSignal(false);
  const [allChannels, setAllChannels] = createSignal(false);
  const [importActive, setImportActive] = createSignal(false);
  /** `undefined` until it is read. */
  const [automationRead, setAutomation] = createSignal<boolean>();
  const automation = () => automationRead() ?? false;
  const [saves, setSaves] = createSignal(0);
  /** Changes whenever something that Home lists or Watch shows may have. */
  const [changes, setChanges] = createSignal(0);
  const { scans, receive: track, resume } = createScans();
  const current = createMemo(() => {
    const page = route();
    return page.kind === "channel" ? page.id : undefined;
  });
  const placedChannel = createMemo(() => {
    const page = place();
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
  const search = createMemo(() => {
    const page = route();
    return page.kind === "search" ? page.search : undefined;
  });
  /** Changes the open search in place, so Back leaves the search page. */
  function refine(change: Partial<Search>) {
    const open = searchFromHash(location.hash);
    if (!open) return;
    history.replaceState(history.state, "", searchHref({ ...open, ...change }));
    setRoute(routeFromHash(location.hash, props.initialChannel));
  }
  const shownSong = createMemo(() => {
    const page = route();
    return page.kind === "song" ? page.key : undefined;
  });
  const shownShort = createMemo(() => {
    const page = route();
    return page.kind === "short" ? page.item : undefined;
  });
  const channelTab = createMemo(() => {
    const page = route();
    return page.kind === "channel" ? page.tab : "videos";
  });
  const reloads = createReloads({
    read: (touches) => {
      // Apart from the refreshes below, which would hold it until they land.
      onFlush(() => setChanges((count) => count + 1));
      void refresh(list);
      const id = current();
      if (id && touches(id)) void refresh(detail);
    },
  });
  const list = createMemo(() => reloads.track(props.channels.list()));
  const [avatars, setAvatars] = createSignal<ReadonlyMap<ChannelId, string>>(new Map());
  createEffect(() => list(), {
    effect: (channels) => {
      setAvatars(
        new Map(
          channels.flatMap((channel) => {
            const url = props.channels.avatarUrl(channel);
            return url ? [[channel.id, url]] : [];
          }),
        ),
      );
    },
    // The screens that list the channels show it.
    error: () => {},
  });
  const detail = createMemo(() => {
    const id = current();
    return id ? reloads.track(props.channels.get(id)) : undefined;
  });
  const home = createMemo(() => {
    const page = route();
    return page.kind === "home" ? page : undefined;
  });
  const fail = (error: unknown) => toastError("요청을 처리하지 못했어요.", error);
  const downloads = createDownloads({
    source: () => props.downloads,
    onSaved: (item) => {
      setSaves((count) => count + 1);
      live.leaveToSave(item);
      // In the batch that drops the save's state, which stays until the read lands.
      reloads.now();
    },
    // A save by hand shows a hidden item again.
    onAsked: (item) => hidden.set([item], false),
    onError: fail,
  });
  const live = createLive({
    source: () => props.live,
    onRecording: (item) => downloads.forget(item),
    onPlanned: () => reloads.now(),
    onEnded: (item, saved) => {
      if (saved) downloads.recorded(item);
      downloads.resume(item, () => live.leaveToSave(item));
      reloads.now();
    },
    onError: fail,
  });
  const work = createWork({
    downloads,
    live,
    source: () => props.downloads,
    organize: () => ({ items: (ids) => reloads.track(props.organize.items(ids)) }),
    shown: () => route().kind === "downloads",
    changes: () => changes(),
  });
  const badge = createMemo(() => badgeOf(work.entries()));
  const recorded = createMemo(() =>
    live
      .open()
      .filter((item) => live.recording(item)?.state === "recording")
      .sort()
      .join(" "),
  );
  /** The channels whose streams are being recorded. */
  const [recording, setRecording] = createSignal<ReadonlySet<ChannelId>>(new Set());
  createEffect(
    () => recorded(),
    (items) => {
      if (!items) {
        setRecording(new Set<ChannelId>());
        return;
      }
      let stale = false;
      void props.organize
        .items(items.split(" "))
        .then((found) => {
          if (!stale) setRecording(new Set(found.map((item) => item.channel)));
        })
        .catch(fail);
      return () => {
        stale = true;
      };
    },
  );
  const hidden = createHidden({ source: () => props.organize, onChanged: () => reloads.now() });
  const deletion = createDeletion({
    source: () => props.live,
    onChanged: () => reloads.now(),
  });
  const videos: VideoActions = {
    downloads,
    live,
    hidden,
    deletion,
    open: (item) => props.library.open(item),
    reveal: (item) => props.library.reveal(item),
    browse: (video) => props.channels.player.online.browse(video),
  };
  const ytDlp = createYtDlp({ source: () => props.ytDlpSource });
  const account = createAccount(() => props.account);
  const problems = createProblems({ account, downloads, ytDlp });
  const settings = createSettings();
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
  function visit(id: ChannelId) {
    setRegistering(false);
    reloads.now(id);
    location.hash = `channel/${id}`;
  }
  function receive(event: ScanEventDto) {
    const id = event.channelId;
    if (event.state === "discovered") {
      reloads.soon(id);
      // A batch of the channel may have read its playlists.
      if (id === current()) setSaves((count) => count + 1);
      return;
    }
    track(event);
    // In the batch that ends the scan, so its end never shows before its last videos do.
    if (event.state === "finished" || event.state === "failed") reloads.now(id);
    else if (event.state === "progress" && (event.created || event.updated)) reloads.soon(id);
  }
  onSettled(() => {
    let disposed = false;
    function arriveAt(next: Route) {
      arrive(next.kind === "play" ? { item: next.item, online: next.online } : undefined);
    }
    let shown = pageOf(route());
    function navigate() {
      const asked = routeFromHash(location.hash, props.initialChannel);
      const page = pageOf(asked);
      // A playlist that moves on by itself has already changed the page.
      const fade = page !== shown && !(asked.kind === "play" && asked.item === watching()?.item);
      shown = page;
      if (fade) {
        setHeading(asked);
        flush();
      }
      changePage(() => {
        // A fade applies later, and the address may have moved on by then.
        const next = routeFromHash(location.hash, props.initialChannel);
        // A playlist that moves on by itself has already changed what plays.
        if (next.kind !== "play" || next.item !== watching()?.item) settings.close();
        arriveAt(next);
        setRoute(next);
        setHeading(undefined);
        setRegistering(false);
        flush();
      }, fade);
    }
    async function launch() {
      await props.channels.subscribeEvents((event) => {
        if (!disposed) receive(event);
      });
      const status = await props.channels.refreshStatus();
      if (disposed) return;
      setAutomation(status.automation);
      resume(status.active);
    }
    window.addEventListener("hashchange", navigate);
    arriveAt(routeFromHash(location.hash, props.initialChannel));
    void launch().catch(fail);
    void organizer.load().catch(fail);
    void hidden.load().catch(fail);
    return () => {
      disposed = true;
      window.removeEventListener("hashchange", navigate);
    };
  });
  const add = () => setRegistering(true);
  const relocate = () => void connection.relocate().catch(fail);
  let savingAutomation = false;
  /** Shows the change at once. One more waits until it is saved, so a failure returns to what is. */
  async function saveAutomation(on: boolean) {
    if (savingAutomation) return;
    savingAutomation = true;
    setAutomation(on);
    try {
      setAutomation(await props.channels.setAutomation(on));
    } catch (error) {
      setAutomation(!on);
      fail(error);
    } finally {
      savingAutomation = false;
    }
  }
  const toggleAutomation = () => void saveAutomation(!automation());
  return (
    <ItemActions
      source={props.downloads}
      organizer={organizer}
      translation={translation}
      settings={settings}
      videos={videos}
      avatars={avatars}
    >
      <Shell
        homeHref="#home"
        compact={route().kind === "play" || route().kind === "multiview"}
        search={<SearchBox onQuery={(query) => refine({ query })} />}
        sidebarFooter={
          <>
            <Show when={!connection.connected()}>
              <NavNotice label="아카이브 연결 끊김 · 다른 폴더 선택" onAct={relocate}>
                <Alert
                  tone="warning"
                  title="아카이브 연결이 끊겼어요"
                  action={
                    <Button icon="folder" onClick={relocate}>
                      다른 폴더 선택
                    </Button>
                  }
                >
                  <Show when={connection.away()}>{(reason) => <>{reason()} </>}</Show>
                  지금은 둘러보기만 할 수 있어요. 아카이브를 옮겼다면 옮긴 폴더를 선택하세요.
                </Alert>
              </NavNotice>
            </Show>
            <NavItem
              id={SETTINGS_ENTRY}
              label="설정"
              icon="settings"
              keys="Ctrl ,"
              problem={problemBadge(problems())}
              aria-haspopup="dialog"
              onClick={() => {
                const first = problems()[0];
                settings.open(first && problemWords[first.kind].target);
              }}
            />
          </>
        }
        pages={
          <>
            <NavItem label="홈" icon="home" href="#home" current={place().kind === "home"} />
            <NavItem
              label="멀티뷰"
              icon="multiview"
              href="#multiview"
              count={multiview.entries().length}
              current={place().kind === "multiview"}
            />
            <NavItem
              label="다운로드"
              icon="download"
              href="#downloads"
              count={badge().count}
              alerts={badge().alerts}
              current={place().kind === "downloads"}
            />
            <NavItem
              label="재생목록"
              icon="playlist"
              href="#playlists"
              current={["playlists", "playlist", "collection"].includes(place().kind)}
            />
            <NavItem
              label="내 기록"
              icon="bookmark"
              href="#records"
              current={place().kind === "records"}
            />
          </>
        }
        lists={
          <NavSection label="채널" href="#channels">
            <Errored fallback={() => null}>
              <Loading fallback={<NavSkeleton label="채널 불러오는 중" />}>
                <For
                  each={allChannels() ? list() : list().slice(0, NAV_CHANNELS)}
                  keyed={(channel) => channel.id}
                >
                  {(channel) => (
                    <NavItem
                      label={channel().name}
                      avatar={{ image: avatars().get(channel().id) }}
                      status={
                        recording().has(channel().id)
                          ? "recording"
                          : scans()[channel().id]?.active && scans()[channel().id]?.full
                            ? "collecting"
                            : undefined
                      }
                      href={`#channel/${channel().id}`}
                      current={placedChannel() === channel().id}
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
        }
      >
        <Show when={home()}>
          {(page) => (
            <HomeScreen
              list={page().list}
              source={props.channels}
              changes={changes()}
              track={reloads.track}
              channels={list()}
              downloads={downloads}
              live={live}
              problems={problems()}
              automation={automationRead()}
              onAutomation={toggleAutomation}
              onAdd={add}
            />
          )}
        </Show>
        <Show when={watching() !== undefined}>
          <WatchBoundary>
            <Show when={watching()} keyed>
              {(shown) => (
                <PlayerScreen
                  item={shown.item}
                  capture={live.recording(shown.item)}
                  step={itemStep(downloads, live, shown.item)}
                  turn={shown.turn}
                  changes={changes()}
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
          </WatchBoundary>
        </Show>
        <Show when={shownShort()} keyed>
          {(item) => <ShortsScreen item={item} channels={props.channels} />}
        </Show>
        <Show when={route().kind === "listen"}>
          <ListenScreen source={props.channels.player} />
        </Show>
        <Show when={route().kind === "multiview"}>
          <MultiviewScreen source={props.channels.player} library={props.library} />
        </Show>
        <Show when={search()}>
          {(search) => (
            <LibraryScreen
              source={props.library}
              channels={list()}
              search={search()}
              onChange={refine}
            />
          )}
        </Show>
        <Show when={shownSong()} keyed>
          {(key) => (
            <SongScreen songKey={key} library={props.library} player={props.channels.player} />
          )}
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
            work={work}
            thumbnailUrl={(video) => props.library.thumbnailUrl(video)}
          />
        </Show>
        <Show when={route().kind === "channels" || route().kind === "channel"}>
          <Panel>
            <Page>
              <Errored
                fallback={(error, retry) => (
                  <Failed title="채널을 불러오지 못했어요" error={error()} onRetry={retry} />
                )}
              >
                <Loading
                  on={current()}
                  fallback={
                    <Show when={current()} keyed fallback={<ChannelsSkeleton onAdd={add} />}>
                      {(id) => (
                        <Errored fallback={<ChannelSkeleton id={id} tab={channelTab()} />}>
                          <Loading fallback={<ChannelSkeleton id={id} tab={channelTab()} />}>
                            <ChannelSkeleton
                              id={id}
                              tab={channelTab()}
                              known={list().find((channel) => channel.id === id)}
                            />
                          </Loading>
                        </Errored>
                      )}
                    </Show>
                  }
                >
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
                            memory={props.memory}
                            revision={saves()}
                            live={live}
                            channel={channel()}
                            tab={channelTab()}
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
              onImported={() => reloads.now()}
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
      <SettingsWindow
        settings={settings}
        problems={problems()}
        account={account}
        ytDlp={ytDlp}
        downloads={props.downloads}
        live={props.live}
        onTrashChanged={deletion.report}
        automation={automationRead()}
        onAutomation={(on) => void saveAutomation(on)}
        importing={importActive()}
        onImport={() => {
          settings.close();
          location.hash = "import";
        }}
        openLogs={props.openLogs}
      />
    </ItemActions>
  );
}

function ItemActions(props: {
  source: DownloadsSource;
  organizer: Organizer;
  translation: Translation;
  settings: Settings;
  videos: VideoActions;
  avatars: () => ReadonlyMap<ChannelId, string>;
  children: JSX.Element;
}) {
  const [request, setRequest] = createSignal<Request>();
  return (
    <Organize value={props.organizer}>
      <Singing value={setRequest}>
        <Transcripts value={props.source}>
          <TranslationContext value={props.translation}>
            <SettingsContext value={props.settings}>
              <Videos value={props.videos}>
                <ChannelAvatars value={props.avatars}>{props.children}</ChannelAvatars>
              </Videos>
            </SettingsContext>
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
