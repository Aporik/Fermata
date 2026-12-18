import { createMemo, Errored, For, Loading, Show } from "solid-js";
import type { LibraryPlaylist } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { Page, Panel } from "../ui/layout/panel";
import { VideoCard } from "../ui/layout/video-card";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import styles from "./playlists.module.css";

export function PlaylistsScreen(props: { library: LibrarySource }) {
  const listed = createMemo(() => props.library.playlists());
  return (
    <Panel>
      <Page>
        <Errored
          fallback={(error, retry) => (
            <>
              <PageTitle>재생목록</PageTitle>
              <Alert
                tone="danger"
                title="재생목록을 불러오지 못했어요"
                action={<Button onClick={retry}>다시 시도</Button>}
              >
                {String(error())}
              </Alert>
            </>
          )}
        >
          <Loading
            fallback={
              <>
                <PageTitle>재생목록</PageTitle>
                <div class={styles.grid}>
                  <VideoGridSkeleton label="재생목록 불러오는 중" />
                </div>
              </>
            }
          >
            <PageTitle count={listed().length}>재생목록</PageTitle>
            <Show
              when={listed().length > 0}
              fallback={
                <Empty icon="playlist" title="재생목록이 없어요">
                  채널 다운로드 조건에서 재생목록을 고르면 여기에 모여요.
                </Empty>
              }
            >
              <div class={styles.grid}>
                <VideoGrid>
                  <For each={listed()} keyed={(playlist) => playlist.id}>
                    {(playlist) => <PlaylistCard playlist={playlist()} library={props.library} />}
                  </For>
                </VideoGrid>
              </div>
            </Show>
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function PlaylistCard(props: { playlist: LibraryPlaylist; library: LibrarySource }) {
  const cover = () => {
    const item = props.playlist.coverItem;
    return item ? props.library.thumbnailUrl(item) : undefined;
  };
  const notes = () => {
    const parts: string[] = [];
    if (props.playlist.unavailableCount > 0)
      parts.push(`볼 수 없음 ${props.playlist.unavailableCount}개`);
    if (props.playlist.removedCount > 0) parts.push(`빠짐 ${props.playlist.removedCount}개`);
    return parts.join(" · ");
  };
  return (
    <VideoCard
      title={props.playlist.name}
      href={`#playlist/${props.playlist.id}`}
      image={cover()}
      badge={
        <>
          <Icon name="playlist" size={13} />
          {props.playlist.entryCount}개
        </>
      }
      meta={
        <>
          <Show when={props.playlist.publisherName}>{(name) => <span>{name()}</span>}</Show>
          <span>영상 {props.playlist.entryCount}개</span>
        </>
      }
      detail={notes() ? <span>{notes()}</span> : undefined}
      stack
    />
  );
}
