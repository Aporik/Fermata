import { createMemo, Errored, For, Loading, Show } from "solid-js";
import type {
  LibraryItem,
  PlaylistDetail,
  PlaylistId,
  PlaylistItemEntry,
  PlaylistRemovedEntry,
} from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import type { LibrarySource } from "../library/source";
import { OrganizeMenuItems, SaveToCollectionSub } from "../organize/menu-items";
import { fail, useOrganizer } from "../organize/organizer";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { entryTitle, playlistContext, uploaderOf } from "../player/playlist/entries";
import { PlayButtons } from "../player/playlist/play-buttons";
import { follow, playHref, type Play } from "../player/playlist/playlist";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { Menu, MenuItem } from "../ui/components/menu";
import { formatClock } from "../ui/format";
import { ListPage } from "../ui/layout/list-page";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRowsSkeleton } from "../ui/layout/result-row";
import { VideoRow } from "../ui/layout/video-row";
import styles from "./playlists.module.css";

function formatDay(iso: string) {
  const date = new Date(iso);
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

function itemHref(item: LibraryItem | null) {
  if (!item) return undefined;
  return item.media === "saved" ? `#play/${item.id}` : `#channel/${item.channel}`;
}

function itemStatus(item: LibraryItem | null) {
  if (!item || item.media === "metadataOnly") return undefined;
  return item.media;
}

function itemMenu(item: LibraryItem, library: LibrarySource) {
  const playable = item.media === "saved";
  return (
    <>
      <Show when={playable}>
        <MultiviewMenuItem item={item.id} title={item.title} />
      </Show>
      <OrganizeMenuItems item={item.id} />
      <Show when={playable}>
        <MenuItem
          icon="play"
          onSelect={() =>
            void library.open(item.id).catch((error) => fail(error, "열지 못했어요."))
          }
        >
          기본 플레이어로 열기
        </MenuItem>
      </Show>
      <MenuItem
        icon="folder"
        onSelect={() =>
          void library.reveal(item.id).catch((error) => fail(error, "폴더를 열지 못했어요."))
        }
      >
        폴더 열기
      </MenuItem>
    </>
  );
}

export function PlaylistScreen(props: { library: LibrarySource; id: PlaylistId }) {
  const detail = createMemo(() => props.library.playlist(props.id));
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
              {String(error())}
            </Alert>
          </Page>
        )}
      >
        <Loading
          on={props.id}
          fallback={
            <Page>
              <ResultRowsSkeleton label="재생목록 불러오는 중" />
            </Page>
          }
        >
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
  const hasMeta = () => Boolean(summary().publisherName || summary().observed);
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
          <Show when={organizer}>
            {(organizer) => (
              <Menu
                align="end"
                trigger={(trigger) => (
                  <IconButton {...trigger} icon="more" label="재생목록 메뉴" variant="secondary" />
                )}
              >
                <SaveToCollectionSub organizer={organizer()} items={items()} />
              </Menu>
            )}
          </Show>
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
                      <Avatar name={name()} size="sm" />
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
          <ol class={styles.list}>
            <For each={props.detail.entries}>
              {(entry, index) => (
                <EntryRow
                  entry={entry}
                  position={index() + 1}
                  library={props.library}
                  play={context().entries[index()]?.play ?? null}
                  onFollow={() => follow(context, index())}
                />
              )}
            </For>
          </ol>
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
}) {
  const unavailable = () => props.entry.availability === "unavailable";
  const item = () => props.entry.item;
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
      title={title()}
      href={href()}
      onFollow={play() ? props.onFollow : undefined}
      image={item() ? props.library.thumbnailUrl(item()!) : undefined}
      status={itemStatus(item())}
      badge={
        item()?.durationSeconds !== null && item()?.durationSeconds !== undefined
          ? formatClock(item()!.durationSeconds!)
          : undefined
      }
      dim={unavailable()}
      meta={
        <>
          <Show when={uploader()}>{(name) => <span>{name()}</span>}</Show>
          <Show when={item()?.published}>
            {(published) => <span>{formatPublished(published()).label}</span>}
          </Show>
          <Show when={unavailable()}>
            <span class={styles.unavailable}>
              <Icon name="hide" size={13} />
              볼 수 없음
            </span>
          </Show>
        </>
      }
      menu={item() ? () => itemMenu(item()!, props.library) : undefined}
    />
  );
}

function RemovedRow(props: { entry: PlaylistRemovedEntry; library: LibrarySource }) {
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
      status={itemStatus(item())}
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
        </>
      }
      menu={item() ? () => itemMenu(item()!, props.library) : undefined}
    />
  );
}
