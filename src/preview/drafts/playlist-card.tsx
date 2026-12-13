import type { JSX } from "@solidjs/web";
import { createSignal, Show } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { ContextMenu, Menu, MenuItem, MenuSeparator } from "../../ui/components/menu";
import { Thumbnail } from "../../ui/components/thumbnail";
import type { Playlist } from "./fixtures";
import { deletePlaylist, playlistVideos, renamePlaylist } from "./library";
import styles from "./playlist-card.module.css";
import { href } from "./route";

/** The playlists of a channel come from YouTube, so they have no menu. */
export function PlaylistCard(props: { playlist: Playlist }) {
  const [renaming, setRenaming] = createSignal(false);
  const own = () => !props.playlist.channelId;
  const items = () => (
    <PlaylistMenuItems playlist={props.playlist} onRename={() => setRenaming(true)} />
  );
  return (
    <ContextMenu
      disabled={!own()}
      menu={items()}
      render={(trigger, content) => (
        <li {...trigger} class={styles.card}>
          <div class={styles.cover}>
            <Thumbnail
              image={playlistVideos(props.playlist)[0]?.thumbnail}
              badge={
                <>
                  <Icon name="playlist" size={13} />
                  {props.playlist.items.length}개
                </>
              }
            />
          </div>
          <div class={styles.text}>
            <h2 class={styles.name}>
              <PlaylistName
                playlist={props.playlist}
                renaming={renaming()}
                onEnd={() => setRenaming(false)}
              >
                {(name) => <a href={href({ page: "playlist", id: props.playlist.id })}>{name}</a>}
              </PlaylistName>
            </h2>
            <p class={styles.meta}>영상 {props.playlist.items.length}개</p>
          </div>
          <Show when={own()}>
            <div class={styles.menu}>
              <Menu
                align="end"
                trigger={(button) => (
                  <IconButton {...button} icon="moreVertical" label="재생목록 메뉴" size="sm" />
                )}
              >
                {items()}
              </Menu>
            </div>
          </Show>
          {content}
        </li>
      )}
    />
  );
}

export function PlaylistMenuItems(props: { playlist: Playlist; onRename: () => void }) {
  return (
    <>
      <MenuItem icon="edit" onSelect={() => props.onRename()}>
        이름 바꾸기
      </MenuItem>
      <MenuSeparator />
      <MenuItem icon="trash" danger onSelect={() => void deletePlaylist(props.playlist.id)}>
        재생목록 삭제
      </MenuItem>
    </>
  );
}

/** A name that turns into an input in its place. Escape keeps the old name. */
export function PlaylistName(props: {
  playlist: Playlist;
  renaming: boolean;
  onEnd: () => void;
  children: (name: string) => JSX.Element;
}) {
  let canceled = false;
  return (
    <Show when={props.renaming} fallback={props.children(props.playlist.name)}>
      <input
        class={styles.rename}
        aria-label="재생목록 이름"
        value={props.playlist.name}
        ref={(input) => {
          canceled = false;
          // The menu gives the focus back first.
          setTimeout(() => input.select());
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape") canceled = true;
          if (event.key === "Escape" || (event.key === "Enter" && !event.isComposing))
            event.currentTarget.blur();
        }}
        onBlur={(event) => {
          const name = event.currentTarget.value.trim();
          if (name && !canceled) renamePlaylist(props.playlist.id, name);
          props.onEnd();
        }}
      />
    </Show>
  );
}
