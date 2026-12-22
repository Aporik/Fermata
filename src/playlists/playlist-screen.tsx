import { createMemo, Errored, For, Loading, Show, useContext } from "solid-js";
import { Avatar } from "../ui/components/avatar";
import { ChannelAvatar } from "../channels/channel-avatar";
import type {
  LibraryItem,
  PlaylistDetail,
  PlaylistId,
  PlaylistItemEntry,
  PlaylistRemovedEntry,
} from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { SaveToCollectionSub } from "../organize/menu-items";
import { fail, useOrganizer } from "../organize/organizer";
import { entryTitle, playlistContext, uploaderOf } from "../player/playlist/entries";
import { PlayButtons } from "../player/playlist/play-buttons";
import { follow, playHref, type Play } from "../player/playlist/playlist";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { formatClock } from "../ui/format";
import { ListBar } from "../ui/layout/list-bar";
import { ListPage } from "../ui/layout/list-page";
import { Page, Panel } from "../ui/layout/panel";
import { createRowSelection, SelectableList, type RowSelection } from "../ui/layout/row-selection";
import { VideoRow } from "../ui/layout/video-row";
import { HiddenMark, PublishedDate, SavedMark } from "../videos/published-date";
import { SelectionActions } from "../videos/selection-actions";
import { libraryVideo, Videos, videoStatus, watchedPart } from "../videos/video-actions";
import { VideoMenuItems } from "../videos/video-menu";
import { PlaylistSkeleton } from "./list-skeleton";
import styles from "./playlists.module.css";

function formatDay(iso: string) {
  const date = new Date(iso);
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

function itemHref(item: LibraryItem | null) {
  if (!item) return undefined;
  return item.media === "saved" ? `#play/${item.id}` : `#channel/${item.channel}`;
}

export function PlaylistScreen(props: { library: LibrarySource; id: PlaylistId }) {
  const { deletion } = useContext(Videos);
  const detail = createMemo(() => {
    deletion.changed();
    return props.library.playlist(props.id);
  });
  return (
    <Panel>
      <Errored
        fallback={(error, retry) => (
          <Page>
            <Alert
              tone="danger"
              title="재생목록을 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          </Page>
        )}
      >
        <Loading on={props.id} fallback={<PlaylistSkeleton published />}>
          <Show
            when={detail()}
            fallback={
              <Page>
                <Empty
                  icon="playlist"
                  title="재생목록을 찾을 수 없어요"
                  action={
                    <Button onClick={() => (location.hash = "playlists")}>재생목록 보기</Button>
                  }
                >
                  아카이브에 없는 재생목록이에요.
                </Empty>
              </Page>
            }
          >
            {(found) => <Detail detail={found()} library={props.library} />}
          </Show>
        </Loading>
      </Errored>
    </Panel>
  );
}

function Detail(props: { detail: PlaylistDetail; library: LibrarySource }) {
  const summary = () => props.detail.playlist;
  const cover = () => {
    const item = summary().coverItem;
    return item ? props.library.thumbnailUrl(item) : undefined;
  };
  const count = () => {
    const parts = [`영상 ${summary().entryCount}개`];
    if (summary().unavailableCount > 0) parts.push(`볼 수 없음 ${summary().unavailableCount}개`);
    if (summary().removedCount > 0) parts.push(`빠짐 ${summary().removedCount}개`);
    return parts.join(" · ");
  };
  const organizer = useOrganizer();
  /** What the current entries hold, once each. */
  const items = () => [
    ...new Set(props.detail.entries.flatMap(({ item }) => (item ? [item.id] : []))),
  ];
  const browse = () =>
    void props.library
      .browsePlaylist(summary().source)
      .catch((error) => fail(error, "YouTube를 열지 못했어요."));
  const hasMeta = () => Boolean(summary().publisherName || summary().observed);
  /** An entry by its place, since a playlist can hold a video twice. */
  const keys = createMemo(() => props.detail.entries.map((_, index) => String(index)));
  const selection = createRowSelection({
    keys,
    selectable: (key) => props.detail.entries[Number(key)]?.item !== null,
  });
  const selectable = () => keys().filter((key) => props.detail.entries[Number(key)].item);
  const chosenVideos = () => {
    const entries = selectable().filter((key) => selection.chosen()?.has(key));
    const items = entries.flatMap((key) => props.detail.entries[Number(key)].item ?? []);
    return [...new Map(items.map((item) => [item.id, libraryVideo(item)])).values()];
  };
  const context = createMemo(() =>
    playlistContext(props.detail, (item) => props.library.thumbnailUrl(item)),
  );
  return (
    <ListPage
      image={cover()}
      kind={{ label: "재생목록", href: "#playlists" }}
      name={summary().name}
      count={count()}
      actions={
        <>
          <PlayButtons list={context()} />
          <Menu
            align="end"
            trigger={(trigger) => (
              <IconButton {...trigger} icon="more" label="재생목록 메뉴" variant="secondary" />
            )}
          >
            <Show when={organizer}>
              {(organizer) => (
                <>
                  <SaveToCollectionSub organizer={organizer()} items={items()} />
                  <MenuSeparator />
                </>
              )}
            </Show>
            <MenuItem icon="youtube" onSelect={browse}>
              YouTube에서 열기
            </MenuItem>
          </Menu>
        </>
      }
      meta={
        <Show when={hasMeta()}>
          <>
            <Show when={summary().publisherName}>
              {(name) => (
                <Show
                  when={summary().publisherChannel}
                  fallback={
                    <span class={styles.publisher}>
                      <Avatar name={name()} size="sm" />
                      {name()}
                    </span>
                  }
                >
                  {(channel) => (
                    <a class={styles.publisher} href={`#channel/${channel()}`}>
                      <ChannelAvatar channel={channel()} name={name()} size="sm" />
                      {name()}
                    </a>
                  )}
                </Show>
              )}
            </Show>
            <Show when={summary().observed}>
              {(observed) => <span>마지막 확인 {formatDay(observed())}</span>}
            </Show>
          </>
        </Show>
      }
    >
      <Show
        when={props.detail.entries.length > 0 || props.detail.removed.length > 0}
        fallback={
          <Empty icon="playlist" title="담긴 영상이 없어요">
            재생목록에 담긴 영상이 여기에 나타나요.
          </Empty>
        }
      >
        <Show
          when={props.detail.entries.length > 0}
          fallback={<p class={styles.emptyNote}>현재 목록에 남은 영상이 없어요.</p>}
        >
          <ListBar
            chosen={selection.chosen()}
            all={selectable()}
            onChoose={selection.setChosen}
            actions={(end) => <SelectionActions videos={chosenVideos()} onDone={end} />}
          />
          <SelectableList class={styles.list} selection={selection}>
            <For each={props.detail.entries}>
              {(entry, index) => (
                <EntryRow
                  entry={entry}
                  position={index() + 1}
                  library={props.library}
                  play={context().entries[index()]?.play ?? null}
                  onFollow={() => follow(context, index())}
                  selection={selection.of(String(index()))}
                />
              )}
            </For>
          </SelectableList>
        </Show>
        <Show when={props.detail.removed.length > 0}>
          <section class={styles.section} aria-label="목록에서 빠진 영상">
            <SectionHead count={props.detail.removed.length}>목록에서 빠진 영상</SectionHead>
            <ul class={styles.list}>
              <For each={props.detail.removed}>
                {(entry) => <RemovedRow entry={entry} library={props.library} />}
              </For>
            </ul>
          </section>
        </Show>
      </Show>
    </ListPage>
  );
}

function EntryRow(props: {
  entry: PlaylistItemEntry;
  position: number;
  library: LibrarySource;
  /** Where Watch plays the entry, which `onFollow` opens it on. */
  play: Play | null;
  onFollow: () => void;
  selection: ReturnType<RowSelection["of"]>;
}) {
  const videos = useContext(Videos);
  const unavailable = () => props.entry.availability === "unavailable";
  const item = () => props.entry.item;
  const hidden = () => !!item() && videos.hidden.has(item()!.id);
  const play = () => props.play;
  const href = () => {
    const found = play();
    return found ? playHref(found) : itemHref(item());
  };
  const title = () => entryTitle(props.entry);
  const uploader = () => uploaderOf(props.entry);
  return (
    <VideoRow
      size="row"
      lead={<span class={styles.number}>{props.position}</span>}
      selection={props.selection}
      title={title()}
      href={href()}
      onFollow={play() ? props.onFollow : undefined}
      image={item() ? props.library.thumbnailUrl(item()!) : undefined}
      status={item() ? videoStatus(videos, item()!) : undefined}
      watched={item() ? watchedPart(item()!) : undefined}
      badge={
        item()?.durationSeconds !== null && item()?.durationSeconds !== undefined
          ? formatClock(item()!.durationSeconds!)
          : undefined
      }
      dim={unavailable() || hidden()}
      meta={
        <>
          <Show when={uploader()}>{(name) => <span>{name()}</span>}</Show>
          <Show when={item()?.published}>
            {(published) => <PublishedDate published={published()} />}
          </Show>
          <Show when={item()}>{(item) => <HiddenMark item={item().id} />}</Show>
          <SavedMark saved={item()?.media === "saved"} />
          <Show when={unavailable()}>
            <span class={styles.unavailable}>
              <Icon name="hide" size={13} />
              볼 수 없음
            </span>
          </Show>
        </>
      }
      menu={item() ? () => <VideoMenuItems video={libraryVideo(item()!)} /> : undefined}
    />
  );
}

function RemovedRow(props: { entry: PlaylistRemovedEntry; library: LibrarySource }) {
  const videos = useContext(Videos);
  const item = () => props.entry.item;
  const title = () => props.entry.title ?? item()?.title ?? props.entry.video;
  const uploader = () => uploaderOf(props.entry);
  return (
    <VideoRow
      size="row"
      lead={
        <span class={styles.removedLead}>
          <Show when={props.entry.occurrence > 1} fallback={<Icon name="history" size={14} />}>
            #{props.entry.occurrence}
          </Show>
        </span>
      }
      title={title()}
      href={itemHref(item())}
      image={item() ? props.library.thumbnailUrl(item()!) : undefined}
      status={item() ? videoStatus(videos, item()!) : undefined}
      watched={item() ? watchedPart(item()!) : undefined}
      badge={
        item()?.durationSeconds !== null && item()?.durationSeconds !== undefined
          ? formatClock(item()!.durationSeconds!)
          : undefined
      }
      dim
      meta={
        <>
          <Show when={uploader()}>{(name) => <span>{name()}</span>}</Show>
          <Show when={props.entry.occurrence > 1}>
            <span>{props.entry.occurrence}번째 항목</span>
          </Show>
          <span>마지막 확인 {formatDay(props.entry.seen)}</span>
          <SavedMark saved={item()?.media === "saved"} />
        </>
      }
      menu={item() ? () => <VideoMenuItems video={libraryVideo(item()!)} /> : undefined}
    />
  );
}
