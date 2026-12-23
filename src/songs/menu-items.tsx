import { For, Show } from "solid-js";
import type { Song } from "../desktop/bindings";
import { MenuItem, MenuSub } from "../ui/components/menu";
import { songHref } from "./href";

const distinct = (songs: Song[]) =>
  songs.filter((song, index) => songs.findIndex((other) => other.key === song.key) === index);

/** Opens the song's page. The songs of a medley share one submenu. */
export function SongPageItems(props: { songs: Song[] }) {
  return (
    <Show when={distinct(props.songs).length > 1} fallback={<SongPageList songs={props.songs} />}>
      <MenuSub icon="music" label="곡 페이지 보기">
        <SongPageList songs={props.songs} />
      </MenuSub>
    </Show>
  );
}

/** Opens the page of each distinct song, for a menu with nothing else in it. */
export function SongPageList(props: { songs: Song[] }) {
  const songs = () => distinct(props.songs);
  return (
    <For each={songs()}>
      {(song) => (
        <MenuItem icon="music" onSelect={() => (location.hash = songHref(song.key))}>
          {songs().length > 1 ? song.title : "곡 페이지 보기"}
        </MenuItem>
      )}
    </For>
  );
}
