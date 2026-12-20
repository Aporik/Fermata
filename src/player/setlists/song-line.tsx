import { toast } from "@ui-sdk/solid/toast";
import { Show } from "solid-js";
import { SongPageItems } from "../../songs/menu-items";
import { Icon } from "../../ui/components/icon";
import { MenuItem, MenuSeparator } from "../../ui/components/menu";
import type { Track } from "../tracks";
import { Moment, Songs } from "./moment";
import { placed, songText, unlinked, type Row } from "./setlists";
import styles from "./song-line.module.css";

/** What the setlist knows of the songs on the player's bar. */
export interface BarSongs {
  /** By start. Empty while another version plays alone. */
  tracks: Track[];
  playing: boolean;
  /** Writes a row's performance to a file, which only saved media can. */
  onExtract?: (row: Row, track: Track) => void;
}

/** A line of the shown setlist, or singing no line names, which seeks to its start. */
export function SongLine(props: {
  row: Row | null;
  track: Track | undefined;
  at: number | undefined;
  current: boolean;
  entry: string;
  songs: BarSongs;
  onSeek: (seconds: number) => void;
  /** Searches the library for a song line's title. */
  onSearch: (text: string) => void;
}) {
  const song = () => (props.row && !props.row.nonSong ? props.row : undefined);
  return (
    <Moment
      at={props.at}
      dim={props.row ? props.row.nonSong || (!placed(props.row) && !props.track) : false}
      current={props.current}
      entry={props.entry}
      playing={props.songs.playing}
      onSeek={props.onSeek}
      menu={
        song()
          ? () => (
              <SongItems
                row={song()}
                track={props.track}
                onExtract={props.songs.onExtract}
                onSearch={props.onSearch}
              />
            )
          : undefined
      }
    >
      <Show
        when={props.row}
        fallback={<Songs songs={[{ title: props.track?.title ?? "", artist: null }]} />}
      >
        {(row) => (
          <>
            <Songs songs={row().songs} />
            <Show when={row().first}>
              <span class={styles.new}>New</span>
            </Show>
            <Show when={unlinked(row())}>
              <span class={styles.mark} role="img" aria-label="곡 정보와 연결되지 않음">
                <Icon name="unlink" size={14} />
              </span>
            </Show>
          </>
        )}
      </Show>
    </Moment>
  );
}

function SongItems(props: {
  row: Row | undefined;
  /** The line's performance on the bar, which extraction writes. */
  track: Track | undefined;
  onExtract?: (row: Row, track: Track) => void;
  onSearch: (text: string) => void;
}) {
  return (
    <Show when={props.row}>
      {(row) => (
        <>
          <Show when={props.onExtract}>
            {(extract) => (
              <>
                <MenuItem
                  icon="download"
                  disabled={!props.track}
                  onSelect={() => {
                    if (props.track) extract()(row(), props.track);
                  }}
                >
                  이 곡 추출
                </MenuItem>
                <MenuSeparator />
              </>
            )}
          </Show>
          <SongPageItems songs={row().songs} />
          <MenuItem icon="search" onSelect={() => props.onSearch(row().songs[0]?.title ?? "")}>
            곡 검색
          </MenuItem>
          <MenuItem
            icon="copy"
            onSelect={() => {
              void navigator.clipboard.writeText(songText(row()));
              toast.success("곡명을 복사했어요.");
            }}
          >
            곡명 복사
          </MenuItem>
        </>
      )}
    </Show>
  );
}
