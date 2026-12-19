import { toast } from "@ui-sdk/solid/toast";
import { createSignal, For, Show } from "solid-js";
import { Button } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import { MenuItem } from "../../ui/components/menu";
import { SidePanelActions } from "../../ui/layout/side-panel";
import { focusNext } from "./focus-next";
import { Moment, Moments, Songs } from "./moment";
import { SetlistEditor } from "./setlist-editor";
import { SetlistSources } from "./setlist-sources";
import { placed, songText, unlinked, type Playback, type Row, type Setlists } from "./setlists";
import styles from "./setlist-tab.module.css";

/** The shown setlist beside the player, which moves it to a song, and its editor. */
export function SetlistTab(props: {
  setlists: Setlists;
  playback: Playback;
  /** Searches the library for a song line's title. */
  onSearch: (text: string) => void;
}) {
  return (
    <Show
      when={props.setlists.editing()}
      fallback={
        <Show
          when={
            props.setlists.rows().length > 0 || (props.setlists.view()?.candidates.length ?? 0) > 0
          }
          fallback={
            <Empty
              icon="music"
              title="세트리스트가 없어요"
              action={
                <Button
                  variant="primary"
                  onClick={() => {
                    props.setlists.write();
                    focusNext("#setlist-add input");
                  }}
                >
                  작성
                </Button>
              }
            >
              곡을 적어 두면 눌러서 바로 찾아갈 수 있어요.
            </Empty>
          }
        >
          <Lines setlists={props.setlists} playback={props.playback} onSearch={props.onSearch} />
        </Show>
      }
    >
      <SetlistEditor setlists={props.setlists} playback={props.playback} />
    </Show>
  );
}

function Lines(props: {
  setlists: Setlists;
  playback: Playback;
  onSearch: (text: string) => void;
}) {
  const [bar, setBar] = createSignal<HTMLElement>();
  const rows = () => props.setlists.rows().filter((row) => !row.removed);

  return (
    <>
      <Moments>
        <For each={rows()} keyed={(row) => JSON.stringify(row.key)}>
          {(row) => (
            <Moment
              at={row().start?.at ?? undefined}
              dim={row().nonSong || !placed(row())}
              onSeek={props.playback.seek}
              menu={
                row().nonSong
                  ? undefined
                  : () => <SongItems row={row()} onSearch={props.onSearch} />
              }
            >
              <Songs songs={row().songs} />
              <Show when={row().first}>
                <span class={styles.new}>New</span>
              </Show>
              <Show when={unlinked(row())}>
                <span class={styles.mark} role="img" aria-label="곡 정보와 연결되지 않음">
                  <Icon name="unlink" size={14} />
                </span>
              </Show>
            </Moment>
          )}
        </For>
      </Moments>
      <SidePanelActions ref={setBar}>
        <SetlistSources setlists={props.setlists} playback={props.playback} anchor={bar()} />
        <Button
          id="setlist-edit"
          variant="glass"
          size="lg"
          icon="edit"
          onClick={() => {
            props.setlists.edit();
            focusNext("#setlist-done");
          }}
        >
          편집
        </Button>
      </SidePanelActions>
    </>
  );
}

function SongItems(props: { row: Row; onSearch: (text: string) => void }) {
  return (
    <>
      <MenuItem icon="search" onSelect={() => props.onSearch(props.row.songs[0]?.title ?? "")}>
        곡 검색
      </MenuItem>
      <MenuItem
        icon="copy"
        onSelect={() => {
          void navigator.clipboard.writeText(songText(props.row));
          toast.success("곡명을 복사했어요.");
        }}
      >
        곡명 복사
      </MenuItem>
    </>
  );
}
