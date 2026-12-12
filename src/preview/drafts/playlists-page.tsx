import { PopoverClose } from "@ui-sdk/solid/popover";
import { For } from "solid-js";
import { Button } from "../../ui/components/button";
import { Field } from "../../ui/components/field";
import { PageTitle } from "../../ui/components/heading";
import { Popover } from "../../ui/components/popover";
import { Page, Panel } from "../../ui/layout/panel";
import { VideoGrid } from "../../ui/layout/video-grid";
import styles from "./drafts.module.css";
import { ownPlaylists } from "./fixtures";
import { later } from "./later";
import { PlaylistCard } from "./playlist-card";

export function PlaylistsPage() {
  return (
    <Panel>
      <Page>
        <PageTitle action={<NewPlaylist />}>재생목록</PageTitle>
        <div class={styles.list}>
          <VideoGrid>
            <For each={ownPlaylists}>{(playlist) => <PlaylistCard playlist={playlist} />}</For>
          </VideoGrid>
        </div>
      </Page>
    </Panel>
  );
}

function NewPlaylist() {
  return (
    <Popover
      title="새 재생목록"
      align="end"
      trigger={(trigger) => (
        <Button {...trigger} variant="primary" size="sm" icon="add">
          새 재생목록
        </Button>
      )}
    >
      <Field label="이름" placeholder="아침에 듣는 곡" />
      <PopoverClose
        onClick={later}
        render={(close) => (
          <Button {...close} variant="primary">
            만들기
          </Button>
        )}
      />
    </Popover>
  );
}
