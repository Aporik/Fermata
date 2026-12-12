import { For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { MenuCheckbox, MenuItem, MenuSeparator, MenuSub } from "../../ui/components/menu";
import { editCollaborators } from "./collaborators";
import type { Video } from "./fixtures";
import { later } from "./later";
import {
  addToPlaylist,
  deleteFiles,
  download,
  hide,
  isIn,
  library,
  ownPlaylists,
  removeFromPlaylist,
  toggleMultiview,
  unhide,
} from "./library";
import { askForPlaylist } from "./new-playlist";

/** The items of a video in a list. `children` add ways to take the video out of that list. */
export function VideoMenuItems(props: { video: Video; children?: JSX.Element }) {
  return (
    <>
      <MultiviewItem video={props.video} />
      <MenuSub icon="playlistAdd" label="재생목록에 저장">
        <For each={ownPlaylists()}>
          {(playlist) => (
            <MenuCheckbox
              label={playlist.name}
              checked={isIn(playlist, props.video.id)}
              onChange={(checked) =>
                checked
                  ? addToPlaylist(playlist.id, [props.video.id])
                  : removeFromPlaylist(playlist.id, props.video.id)
              }
            />
          )}
        </For>
        <MenuSeparator />
        <MenuItem icon="add" onSelect={() => askForPlaylist([props.video.id])}>
          새 재생목록
        </MenuItem>
      </MenuSub>
      <Show when={!props.video.savedOn && !props.video.status && !props.video.broadcast}>
        <MenuItem icon="download" onSelect={() => download([props.video.id])}>
          다운로드
        </MenuItem>
      </Show>
      <MenuSeparator />
      <OpenItems video={props.video} />
      <MenuSeparator />
      <ListItems video={props.video}>{props.children}</ListItems>
    </>
  );
}

/** The items of the video that is playing. Saving it to a playlist has its own button. */
export function WatchMenuItems(props: { video: Video }) {
  return (
    <>
      <MultiviewItem video={props.video} />
      <MenuSeparator />
      <MenuSub icon="refresh" label="다시 수집">
        <For each={["영상", "정보", "자막", ...(props.video.kind === "live" ? ["채팅"] : [])]}>
          {(part) => <MenuItem onSelect={later}>{part}</MenuItem>}
        </For>
        <Show when={props.video.kind === "live"}>
          <MenuItem onSelect={later}>세트리스트</MenuItem>
        </Show>
      </MenuSub>
      <Show when={props.video.kind === "live"}>
        <MenuItem icon="analyze" onSelect={later}>
          노래 구간 분석
        </MenuItem>
      </Show>
      <MenuItem icon="history" onSelect={later}>
        정보 이력
      </MenuItem>
      <MenuSeparator />
      <OpenItems video={props.video} />
      <MenuSeparator />
      <ListItems video={props.video} />
    </>
  );
}

function MultiviewItem(props: { video: Video }) {
  const inside = () => library.multiview.includes(props.video.id);
  return (
    <MenuItem
      icon={inside() ? "close" : "multiviewAdd"}
      onSelect={() => toggleMultiview(props.video.id)}
    >
      {inside() ? "멀티뷰에서 빼기" : "멀티뷰에 추가"}
    </MenuItem>
  );
}

function OpenItems(props: { video: Video }) {
  return (
    <>
      <MenuItem icon="folder" disabled={!props.video.savedOn} onSelect={later}>
        탐색기에서 열기
      </MenuItem>
      <MenuItem icon="youtube" onSelect={later}>
        YouTube에서 열기
      </MenuItem>
    </>
  );
}

function ListItems(props: { video: Video; children?: JSX.Element }) {
  return (
    <>
      <MenuItem icon="people" onSelect={() => editCollaborators(props.video.id)}>
        공동작업자 편집
      </MenuItem>
      <MenuItem
        icon={props.video.hidden ? "show" : "hide"}
        onSelect={() => (props.video.hidden ? unhide : hide)([props.video.id])}
      >
        {props.video.hidden ? "다시 보이기" : "목록에서 숨기기"}
      </MenuItem>
      {props.children}
      <MenuItem
        icon="trash"
        danger
        disabled={!props.video.savedOn}
        onSelect={() => void deleteFiles([props.video.id])}
      >
        삭제
      </MenuItem>
    </>
  );
}
