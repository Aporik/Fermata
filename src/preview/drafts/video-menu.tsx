import { toast } from "@ui-sdk/solid/toast";
import { For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { confirm } from "../../ui/components/dialog";
import { MenuItem, MenuSeparator, MenuSub } from "../../ui/components/menu";
import { ownPlaylists, type Video } from "./fixtures";
import { later } from "./later";

/** The items of every video menu. `children` add ways to take the video out of a list. */
export function VideoMenuItems(props: { video: Video; children?: JSX.Element }) {
  return (
    <>
      <MenuItem icon="multiviewAdd" onSelect={later}>
        멀티뷰에 추가
      </MenuItem>
      <MenuSub icon="playlistAdd" label="재생목록에 저장">
        <PlaylistItems />
      </MenuSub>
      <Show when={!props.video.saved}>
        <MenuItem icon="download" onSelect={later}>
          다운로드
        </MenuItem>
      </Show>
      <MenuSeparator />
      <MenuItem icon="folder" disabled={!props.video.saved} onSelect={later}>
        탐색기에서 열기
      </MenuItem>
      <MenuItem icon="youtube" onSelect={later}>
        YouTube에서 열기
      </MenuItem>
      <MenuSeparator />
      <MenuItem icon="people" onSelect={later}>
        함께한 채널 편집
      </MenuItem>
      <MenuItem icon="hide" onSelect={later}>
        목록에서 숨기기
      </MenuItem>
      {props.children}
      <MenuItem icon="trash" danger onSelect={() => askToDelete(1)}>
        삭제
      </MenuItem>
    </>
  );
}

export function PlaylistItems(props: { onDone?: () => void }) {
  return (
    <>
      <For each={ownPlaylists}>
        {(playlist) => (
          <MenuItem
            icon="playlist"
            onSelect={() => {
              toast.success("재생목록에 저장했어요.", { description: playlist.name });
              props.onDone?.();
            }}
          >
            {playlist.name}
          </MenuItem>
        )}
      </For>
      <MenuSeparator />
      <MenuItem icon="add" onSelect={later}>
        새 재생목록
      </MenuItem>
    </>
  );
}

/** Resolves `true` when the user agreed. The draft deletes nothing. */
export async function askToDelete(count: number) {
  const agreed = await confirm({
    title: `영상 ${count}개를 삭제할까요?`,
    description: "보존한 파일도 함께 사라지고 되돌릴 수 없어요.",
    confirmLabel: "삭제",
    danger: true,
  });
  if (agreed) later();
  return agreed;
}
