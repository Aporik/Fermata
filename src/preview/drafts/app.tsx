import { createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { ConfirmDialog } from "../../ui/components/dialog";
import { SearchField } from "../../ui/components/field";
import { ToastHost } from "../../ui/components/toast";
import { Page, Panel } from "../../ui/layout/panel";
import { NavItem, NavSection, Shell } from "../../ui/layout/shell";
import { AddChannel } from "./add-channel";
import { ChannelPage } from "./channel-page";
import { ChannelsPage } from "./channels-page";
import styles from "./drafts.module.css";
import { CollaboratorsDialog } from "./collaborators";
import { HomePage } from "./home-page";
import { later } from "./later";
import { findVideo, library, ownPlaylists, registeredChannels } from "./library";
import { MultiviewPage } from "./multiview-page";
import { NewPlaylistDialog } from "./new-playlist";
import { NotDesigned } from "./not-designed";
import { PlaylistPage } from "./playlist-page";
import { PlaylistsPage } from "./playlists-page";
import { href, navigate, only, route } from "./route";
import { SearchPage } from "./search-page";
import { WatchPage } from "./watch-page";

const pages = [
  { page: "home", label: "홈", icon: "home" },
  { page: "multiview", label: "멀티뷰", icon: "multiview" },
  { page: "downloads", label: "다운로드", icon: "download" },
  { page: "insights", label: "인사이트", icon: "insights" },
] as const;

export function Drafts() {
  return (
    <>
      <Shell
        homeHref={href({ page: "home" })}
        search={<Search />}
        pages={<Pages />}
        lists={<Lists />}
        sidebarFooter={
          <NavItem
            label="설정"
            icon="settings"
            href={href({ page: "settings" })}
            current={route().page === "settings"}
          />
        }
        compact={route().page === "watch" || route().page === "multiview"}
        onMinimize={later}
        onMaximize={later}
        onClose={later}
      >
        <Switch>
          <Match when={only(route(), "home")}>{(home) => <HomePage list={home().list} />}</Match>
          <Match when={only(route(), "search")}>
            {(search) => (
              <Show when={search().query} keyed>
                {(query) => <SearchPage query={query} />}
              </Show>
            )}
          </Match>
          <Match when={route().page === "multiview"}>
            <MultiviewPage />
          </Match>
          <Match when={only(route(), "channel")}>
            {(channel) => (
              <Show when={channel().id} keyed>
                {(id) => <ChannelPage id={id} tab={channel().tab} />}
              </Show>
            )}
          </Match>
          <Match when={only(route(), "playlist")}>
            {(playlist) => (
              <Show when={playlist().id} keyed>
                {(id) => <PlaylistPage id={id} />}
              </Show>
            )}
          </Match>
          <Match when={only(route(), "watch")}>
            {(watch) => (
              <Show when={watch().id} keyed>
                {(id) => (
                  <WatchPage video={findVideo(id)} playlist={watch().playlist} at={watch().at} />
                )}
              </Show>
            )}
          </Match>
          <Match when={route().page === "channels"}>
            <ChannelsPage />
          </Match>
          <Match when={route().page === "playlists"}>
            <PlaylistsPage />
          </Match>
          <Match when={true}>
            <Panel>
              <Page>
                <div class={styles.empty}>
                  <Switch fallback={<NotDesigned icon="settings" />}>
                    <Match when={route().page === "downloads"}>
                      <NotDesigned icon="download" />
                    </Match>
                    <Match when={route().page === "insights"}>
                      <NotDesigned icon="insights" />
                    </Match>
                  </Switch>
                </div>
              </Page>
            </Panel>
          </Match>
        </Switch>
      </Shell>
      <CollaboratorsDialog />
      <NewPlaylistDialog />
      <ConfirmDialog />
      <ToastHost />
    </>
  );
}

function Pages() {
  return (
    <For each={pages}>
      {(item) => (
        <NavItem
          label={item.label}
          icon={item.icon}
          href={href(item)}
          current={route().page === item.page}
          count={item.page === "multiview" ? library.multiview.length : undefined}
          alerts={item.page === "downloads" ? 2 : undefined}
        />
      )}
    </For>
  );
}

function Lists() {
  return (
    <>
      <NavSection label="채널" href={href({ page: "channels" })}>
        <For each={registeredChannels()}>
          {(channel) => (
            <NavItem
              label={channel.name}
              avatar={{ image: channel.image }}
              href={href({ page: "channel", id: channel.id, tab: "videos" })}
              current={only(route(), "channel")?.id === channel.id}
              status={channel.status === "recording" ? "recording" : undefined}
            />
          )}
        </For>
        <AddChannel trigger={(trigger) => <NavItem {...trigger} label="채널 추가" icon="add" />} />
      </NavSection>
      <NavSection
        label="재생목록"
        href={href({ page: "playlists" })}
        compactIcon="playlist"
        current={route().page === "playlists" || route().page === "playlist"}
      >
        <For each={ownPlaylists()}>
          {(playlist) => (
            <NavItem
              label={playlist.name}
              icon="playlist"
              href={href({ page: "playlist", id: playlist.id })}
              current={only(route(), "playlist")?.id === playlist.id}
            />
          )}
        </For>
      </NavSection>
    </>
  );
}

function Search() {
  // Follows the page, so the field says what a result page shows.
  const [query, setQuery] = createSignal(() => only(route(), "search")?.query ?? "");
  let input: HTMLInputElement | undefined;
  onSettled(() => {
    const focus = (event: KeyboardEvent) => {
      if (event.key !== "k" || !event.ctrlKey) return;
      event.preventDefault();
      input?.focus();
    };
    addEventListener("keydown", focus);
    return () => removeEventListener("keydown", focus);
  });
  return (
    <SearchField
      ref={(element) => (input = element)}
      label="제목·채널·세트리스트 검색"
      keys="Ctrl K"
      value={query()}
      onInput={setQuery}
      onSubmit={() => query().trim() && navigate({ page: "search", query: query().trim() })}
    />
  );
}
