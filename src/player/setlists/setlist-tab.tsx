import { toast } from "@ui-sdk/solid/toast";
import { createMemo, createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import { SongPageItems } from "../../songs/menu-items";
import { MenuItem, MenuSeparator } from "../../ui/components/menu";
import { SidePanelActions } from "../../ui/layout/side-panel";
import { focusNext } from "./focus-next";
import { Moment, Moments, Songs } from "./moment";
import { SetlistEditor } from "./setlist-editor";
import { SetlistSources } from "./setlist-sources";
import { playingAt, rowKey, type Track } from "../tracks";
import { placed, songText, unlinked, type Playback, type Row, type Setlists } from "./setlists";
import styles from "./setlist-tab.module.css";

/** What the setlist knows of the songs on the player's bar. */
export interface BarSongs {
  /** By start. Empty while another version plays alone. */
  tracks: Track[];
  playing: boolean;
  /** Writes a row's performance to a file, which only saved media can. */
  onExtract?: (row: Row, track: Track) => void;
}

/** The shown setlist beside the player, which moves it to a song, and its editor. */
export function SetlistTab(props: {
  setlists: Setlists;
  playback: Playback;
  songs: BarSongs;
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
            <>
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
              <SidePanelActions>
                <Refresh setlists={props.setlists} />
              </SidePanelActions>
            </>
          }
        >
          <Lines
            setlists={props.setlists}
            playback={props.playback}
            songs={props.songs}
            onSearch={props.onSearch}
          />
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
  songs: BarSongs;
  onSearch: (text: string) => void;
}) {
  const [bar, setBar] = createSignal<HTMLElement>();
  const rows = () => props.setlists.rows().filter((row) => !row.removed);
  const current = createMemo(() => {
    const row = playingAt(props.songs.tracks, props.playback.position())?.row;
    return row ? rowKey(row) : undefined;
  });
  const byRow = createMemo(() => {
    const tracks = new Map<string, Track>();
    for (const track of props.songs.tracks) {
      const key = track.row && rowKey(track.row);
      if (key && !tracks.has(key)) tracks.set(key, track);
    }
    return tracks;
  });
  const trackOf = (row: Row) => byRow().get(rowKey(row.key));

  return (
    <>
      <Moments>
        <For each={rows()} keyed={(row) => rowKey(row.key)}>
          {(row) => (
            <Moment
              at={row().start?.at ?? trackOf(row())?.start}
              dim={row().nonSong || (!placed(row()) && !trackOf(row()))}
              current={current() === rowKey(row().key)}
              playing={props.songs.playing}
              onSeek={props.playback.seek}
              menu={
                row().nonSong
                  ? undefined
                  : () => (
                      <SongItems
                        row={row()}
                        track={trackOf(row())}
                        onExtract={props.songs.onExtract}
                        onSearch={props.onSearch}
                      />
                    )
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
        <Refresh setlists={props.setlists} />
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

/** Checks the sources now. Its own icon shows the check on its way. */
function Refresh(props: { setlists: Setlists }) {
  return (
    <IconButton
      icon={props.setlists.refreshing() ? "loading" : "refresh"}
      label="세트리스트 새로고침"
      variant="glass"
      size="lg"
      disabled={props.setlists.refreshing()}
      onClick={() => void props.setlists.refresh()}
    />
  );
}

function SongItems(props: {
  row: Row;
  /** The row's performance on the bar, which extraction writes. */
  track: Track | undefined;
  onExtract?: (row: Row, track: Track) => void;
  onSearch: (text: string) => void;
}) {
  return (
    <>
      <Show when={props.onExtract}>
        {(extract) => (
          <>
            <MenuItem
              icon="download"
              disabled={!props.track}
              onSelect={() => {
                if (props.track) extract()(props.row, props.track);
              }}
            >
              이 곡 추출
            </MenuItem>
            <MenuSeparator />
          </>
        )}
      </Show>
      <SongPageItems songs={props.row.songs} />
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
