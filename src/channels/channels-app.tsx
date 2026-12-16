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
} from "solid-js";
import type { ChannelId, ScanEventDto } from "../desktop/bindings";
import { createDownloads } from "../downloads/downloads";
import type { DownloadsSource } from "../downloads/source";
import { ImportScreen } from "../import/import-screen";
import type { ImportSource } from "../import/import-source";
import { LibraryScreen } from "../library/library-screen";
import type { LibrarySource } from "../library/source";
import { SettingsScreen } from "../settings/settings-screen";
import type { YtDlpSource } from "../settings/source";
import { createYtDlp } from "../settings/yt-dlp";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Page, Panel } from "../ui/layout/panel";
import { NavItem, NavSection, Shell } from "../ui/layout/shell";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import { ChannelsList } from "./channels-list";
import { ChannelView } from "./channel-view";
import { RegisterChannelDialog } from "./register-dialog";
import type { ChannelsSource, Scan } from "./source";
import styles from "./channels-app.module.css";

type Route =
  | { kind: "channels" }
  | { kind: "channel"; id: ChannelId }
  | { kind: "import" }
  | { kind: "library" }
  | { kind: "settings" };
const interval = 15 * 60 * 1000;
function routeFromHash(initial?: ChannelId): Route {
  const hash = location.hash;
  if (hash === "#import") return { kind: "import" };
  if (hash === "#library") return { kind: "library" };
  if (hash === "#settings") return { kind: "settings" };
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
  ytDlpSource: YtDlpSource;
  initialChannel?: ChannelId;
}) {
  const [route, setRoute] = createSignal<Route>(routeFromHash(props.initialChannel));
  const [registering, setRegistering] = createSignal(false);
  const [importActive, setImportActive] = createSignal(false);
  const [paused, setPaused] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [byChannel, setScans] = createStore<Record<string, ChannelScans>>({});
  const scans = createMemo(() =>
    Object.fromEntries(Object.entries(byChannel).map(([id, channel]) => [id, aggregate(channel)])),
  );
  const current = createMemo(() => {
    const page = route();
    return page.kind === "channel" ? page.id : undefined;
  });
  const list = createMemo(() => props.channels.list());
  const detail = createMemo(() => {
    const id = current();
    return id ? props.channels.get(id) : undefined;
  });
  const fail = (error: unknown) => setProblem(String(error));
  const downloads = createDownloads({
    source: () => props.downloads,
    onSaved: () => reload(),
    onError: fail,
  });
  const ytDlp = createYtDlp({ source: () => props.ytDlpSource });
  function reload(id?: ChannelId) {
    void refresh(list);
    if (current() && (!id || current() === id)) void refresh(detail);
  }
  function visit(id: ChannelId) {
    setRegistering(false);
    reload(id);
    location.hash = `channel/${id}`;
  }
  function receive(event: ScanEventDto) {
    const id = event.channelId;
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
    let timer: number | undefined;
    let last = 0;
    function navigate() {
      setRoute(routeFromHash(props.initialChannel));
      setRegistering(false);
    }
    function schedule() {
      window.clearTimeout(timer);
      if (document.visibilityState !== "visible" || disposed) return;
      const remaining = last + interval - Date.now();
      if (remaining <= 0 && !paused()) {
        last = Date.now();
        void props.channels.refreshSubscribed().catch(fail);
      }
      timer = window.setTimeout(schedule, remaining > 0 ? remaining : interval);
    }
    async function launch() {
      await props.channels.subscribeEvents((event) => {
        if (!disposed) receive(event);
      });
      const status = await props.channels.refreshStatus();
      if (disposed) return;
      setPaused(status.paused);
      setScans((draft) => {
        for (const id of status.active) draft[id] ??= { continuing: true, sources: {} };
      });
      document.addEventListener("visibilitychange", schedule);
      timer = window.setTimeout(schedule, interval);
      if (!status.paused) {
        last = Date.now();
        await props.channels.refreshSubscribed();
      }
    }
    window.addEventListener("hashchange", navigate);
    void launch().catch(fail);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
      window.removeEventListener("hashchange", navigate);
    };
  });
  const add = () => setRegistering(true);
  return (
    <>
      <Shell
        homeHref="#channels"
        compact={false}
        search={null}
        sidebarFooter={
          <>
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
            <NavItem
              label="검색"
              icon="search"
              href="#library"
              current={route().kind === "library"}
            />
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
        <Show when={route().kind === "library"}>
          <LibraryScreen source={props.library} />
        </Show>
        <Show when={route().kind === "settings"}>
          <SettingsScreen ytDlp={ytDlp} />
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
                            downloads={downloads}
                            channel={channel()}
                            scan={scans()[id]}
                            paused={paused()}
                            onPause={() => {
                              void props.channels
                                .setRefreshPaused(!paused())
                                .then(setPaused)
                                .catch(fail);
                            }}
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
    </>
  );
}
