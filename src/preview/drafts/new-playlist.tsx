import { createSignal, For, Show } from "solid-js";
import { Dialog } from "../../ui/components/dialog";
import { NameForm } from "../../ui/components/name-form";
import { Popover, PopoverCheck, PopoverNew, PopoverSeparator } from "../../ui/components/popover";
import type { Trigger } from "../../ui/components/menu";
import { addToPlaylist, createPlaylist, isIn, ownPlaylists, removeFromPlaylist } from "./library";
import styles from "./drafts.module.css";

/** Saves videos to playlists at once. A box is checked while every video is in the playlist. */
export function SaveToPlaylist(props: {
  trigger: Trigger;
  videoIds: string[];
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <Popover
      title="재생목록에 저장"
      align="end"
      trigger={props.trigger}
      onOpenChange={props.onOpenChange}
    >
      <For each={ownPlaylists()}>
        {(playlist) => (
          <PopoverCheck
            label={playlist.name}
            value={`${playlist.items.length}개`}
            checked={props.videoIds.every((id) => isIn(playlist, id))}
            onChange={(checked) => {
              if (checked) addToPlaylist(playlist.id, props.videoIds);
              else for (const id of props.videoIds) removeFromPlaylist(playlist.id, id);
            }}
          />
        )}
      </For>
      <PopoverSeparator />
      <PopoverNew
        label="새 재생목록"
        placeholder="재생목록 이름"
        submitLabel="만들기"
        onSubmit={(name) => createPlaylist(name, props.videoIds)}
      />
    </Popover>
  );
}

const [waiting, setWaiting] = createSignal<string[]>();

/** Opens `NewPlaylistDialog`, for a menu that closes before the name is typed. */
export const askForPlaylist = (videoIds: string[]) => setWaiting(videoIds);

/** Place one near the app's root. */
export function NewPlaylistDialog() {
  return (
    <Dialog
      title="새 재생목록"
      open={waiting() !== undefined}
      onOpenChange={(open) => !open && setWaiting(undefined)}
    >
      <Show when={waiting()}>
        {(videoIds) => (
          <div class={styles.form}>
            <NameForm
              focused
              label="재생목록 이름"
              placeholder="재생목록 이름"
              submitLabel="만들기"
              onSubmit={(name) => {
                createPlaylist(name, videoIds());
                setWaiting(undefined);
              }}
            />
          </div>
        )}
      </Show>
    </Dialog>
  );
}
