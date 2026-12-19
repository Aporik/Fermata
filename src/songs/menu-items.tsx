import { For, Show } from "solid-js";
import type { Song } from "../desktop/bindings";
import { MenuItem } from "../ui/components/menu";
import { songHref } from "./href";

/** Opens the page of each distinct song, naming the song when a line has several. */
export function SongPageItems(props: { songs: Song[] }) {
  const distinct = () =>
    props.songs.filter(
      (song, index) => props.songs.findIndex((other) => other.key === song.key) === index,
    );
  return (
    <Show when={distinct().length > 1} fallback={<PageItem song={distinct()[0]} />}>
      <For each={distinct()}>{(song) => <PageItem song={song} named />}</For>
    </Show>
  );
}

function PageItem(props: { song: Song | undefined; named?: boolean }) {
  return (
    <Show when={props.song}>
      {(song) => (
        <MenuItem icon="music" onSelect={() => (location.hash = songHref(song().key))}>
          {props.named ? `${song().title} 곡 페이지` : "곡 페이지 보기"}
        </MenuItem>
      )}
    </Show>
  );
}
