import { createEffect, createMemo, Errored, For, Loading, refresh, Show } from "solid-js";
import type { ChannelDetail } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { PlaylistCard } from "../playlists/playlists-screen";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";

/** The followed playlists that a channel published. */
export function ChannelPlaylists(props: {
  channel: ChannelDetail;
  library: LibrarySource;
  /** Changes whenever playlists may have been added. */
  revision: number;
  onCollect: () => void;
}) {
  const listed = createMemo(async () => {
    const channel = props.channel.id;
    const all = await props.library.playlists();
    return all.filter((playlist) => playlist.publisherChannel === channel);
  });
  // The first run only reads the revision the memo already loaded with.
  let loaded = false;
  createEffect(
    () => props.revision,
    () => {
      if (loaded) void refresh(listed);
      loaded = true;
    },
  );
  return (
    <Errored
      fallback={(error, retry) => (
        <Alert
          tone="danger"
          title="재생목록을 불러오지 못했어요"
          action={<Button onClick={retry}>다시 시도</Button>}
        >
          <ErrorText error={error()} />
        </Alert>
      )}
    >
      <Loading fallback={<VideoGridSkeleton label="재생목록 불러오는 중" stack />}>
        <Show
          when={listed().length > 0}
          fallback={
            <Empty
              icon="playlist"
              title="받은 재생목록이 없어요"
              action={
                <Show when={props.channel.sources.length}>
                  <Button icon="download" onClick={() => props.onCollect()}>
                    다운로드
                  </Button>
                </Show>
              }
            >
              이 채널이 만든 재생목록을 받으면 여기에 나타나요.
            </Empty>
          }
        >
          <VideoGrid>
            <For each={listed()} keyed={(playlist) => playlist.id}>
              {(playlist) => <PlaylistCard playlist={playlist()} library={props.library} />}
            </For>
          </VideoGrid>
        </Show>
      </Loading>
    </Errored>
  );
}
