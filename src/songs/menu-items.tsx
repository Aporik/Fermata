import { For, Show } from "solid-js";
import type { Song } from "../desktop/bindings";
import { MenuItem, MenuSub } from "../ui/components/menu";
import { songHref } from "./href";

const distinct = (songs: Song[]) =>
  songs.filter((song, index) => songs.findIndex((other) => other.key === song.key) === index);

/** Opens the song's page. The songs of a medley share one submenu, unless `flat`. */
export function SongPageItems(props: {
  songs: Song[];
  /** For a menu with nothing else in it. */
  flat?: boolean;
}) {
  const songs = () => distinct(props.songs);
  const items = (name: (title: string) => string) => (
    <For each={songs()}>
      {(song) => (
        <MenuItem icon="music" onSelect={() => (location.hash = songHref(song.key))}>
          {name(song.title)}
        </MenuItem>
      )}
    </For>
  );
  return (
    <Show when={songs().length > 1} fallback={items(() => "곡 페이지 보기")}>
      <Show when={!props.flat} fallback={items((title) => `${title} 곡 페이지`)}>
        <MenuSub icon="music" label="곡 페이지 보기">
          {items((title) => title)}
        </MenuSub>
      </Show>
    </Show>
  );
}
