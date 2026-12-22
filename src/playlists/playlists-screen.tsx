import { createMemo, Errored, For, Loading, Show } from "solid-js";
import type { LibraryPlaylist } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { CollectionGrid } from "../organize/collection-grid";
import { NewCollectionButton } from "../organize/new-collection";
import type { Organizer } from "../organize/organizer";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { Page, Panel } from "../ui/layout/panel";
import { VideoCard } from "../ui/layout/video-card";
import { VideoGrid } from "../ui/layout/video-grid";
import styles from "./playlists.module.css";

/** The person's own lists, then the playlists followed on YouTube. */
export function PlaylistsScreen(props: { organizer: Organizer; library: LibrarySource }) {
  return (
    <Panel>
      <Page>
        <PageTitle action={<NewCollectionButton organizer={props.organizer} />}>재생목록</PageTitle>
        <div class={styles.grid}>
          <CollectionGrid organizer={props.organizer} library={props.library} />
        </div>
        <Followed library={props.library} />
      </Page>
    </Panel>
  );
}

function Followed(props: { library: LibrarySource }) {
  const listed = createMemo(() => props.library.playlists());
  return (
    <Errored
      fallback={(error, retry) => (
        <section class={styles.section}>
          <SectionHead>YouTube 재생목록</SectionHead>
          <Alert
            tone="danger"
            title="재생목록을 불러오지 못했어요"
            action={<Button onClick={retry}>다시 시도</Button>}
          >
            <ErrorText error={error()} />
          </Alert>
        </section>
      )}
    >
      {/* The section only shows once it is known to hold any, so it has no skeleton. */}
      <Loading fallback={null}>
        <Show when={listed().length > 0}>
          <section class={styles.section}>
            <SectionHead count={listed().length}>YouTube 재생목록</SectionHead>
            <div class={styles.grid}>
              <VideoGrid>
                <For each={listed()} keyed={(playlist) => playlist.id}>
                  {(playlist) => <PlaylistCard playlist={playlist()} library={props.library} />}
                </For>
              </VideoGrid>
            </div>
          </section>
        </Show>
      </Loading>
    </Errored>
  );
}

export function PlaylistCard(props: { playlist: LibraryPlaylist; library: LibrarySource }) {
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
