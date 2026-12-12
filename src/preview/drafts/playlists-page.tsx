import { createSignal, For, Show } from "solid-js";
import { Button } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { PageTitle } from "../../ui/components/heading";
import { NameForm } from "../../ui/components/name-form";
import { Popover } from "../../ui/components/popover";
import { Page, Panel } from "../../ui/layout/panel";
import { VideoGrid } from "../../ui/layout/video-grid";
import styles from "./drafts.module.css";
import { createPlaylist, ownPlaylists } from "./library";
import { PlaylistCard } from "./playlist-card";

export function PlaylistsPage() {
  return (
    <Panel>
      <Page>
        <PageTitle action={<NewPlaylist />}>재생목록</PageTitle>
        <div class={styles.list}>
          <Show
            when={ownPlaylists().length > 0}
            fallback={
              <Empty icon="playlist" title="재생목록이 없어요">
                마음에 드는 영상을 모아 이어서 볼 수 있어요.
              </Empty>
            }
          >
            <VideoGrid>
              <For each={ownPlaylists()}>{(playlist) => <PlaylistCard playlist={playlist} />}</For>
            </VideoGrid>
          </Show>
        </div>
      </Page>
    </Panel>
  );
}

function NewPlaylist() {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="새 재생목록"
      align="end"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} variant="primary" size="sm" icon="add">
          새 재생목록
        </Button>
      )}
    >
      <NameForm
        focused
        label="재생목록 이름"
        placeholder="재생목록 이름"
        submitLabel="만들기"
        onSubmit={(name) => {
          createPlaylist(name);
          setOpen(false);
        }}
      />
    </Popover>
  );
}
