import { IconButton } from "../../ui/components/button";
import { confirm } from "../../ui/components/dialog";
import { Icon } from "../../ui/components/icon";
import { Menu, MenuItem, MenuSeparator } from "../../ui/components/menu";
import { Thumbnail } from "../../ui/components/thumbnail";
import { playlistVideos, type Playlist } from "./fixtures";
import { later } from "./later";
import styles from "./playlist-card.module.css";
import { href } from "./route";

export function PlaylistCard(props: { playlist: Playlist }) {
  const count = () => props.playlist.videoIds.length;
  return (
    <li class={styles.card}>
      <div class={styles.cover}>
        <Thumbnail
          image={playlistVideos(props.playlist)[0].thumbnail}
          badge={
            <>
              <Icon name="playlist" size={13} />
              {count()}개
            </>
          }
        />
      </div>
      <div class={styles.text}>
        <h2 class={styles.name}>
          <a href={href({ page: "playlist", id: props.playlist.id })}>{props.playlist.name}</a>
        </h2>
        <p class={styles.meta}>영상 {count()}개</p>
      </div>
      <div class={styles.menu}>
        <PlaylistMenu own={!props.playlist.channelId} />
      </div>
    </li>
  );
}

export function PlaylistMenu(props: { own: boolean; variant?: "secondary" }) {
  return (
    <Menu
      align="end"
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          icon={props.variant ? "more" : "moreVertical"}
          label="재생목록 메뉴"
          variant={props.variant}
          size={props.variant ? "md" : "sm"}
        />
      )}
    >
      <MenuItem icon="download" onSelect={later}>
        모두 다운로드
      </MenuItem>
      <MenuSeparator />
      <MenuItem icon="edit" disabled={!props.own} onSelect={later}>
        이름 바꾸기
      </MenuItem>
      <MenuItem icon="trash" danger disabled={!props.own} onSelect={ask}>
        삭제
      </MenuItem>
    </Menu>
  );
}

async function ask() {
  const agreed = await confirm({
    title: "이 재생목록을 삭제할까요?",
    description: "재생목록만 사라지고 영상은 그대로 남아요.",
    confirmLabel: "삭제",
    danger: true,
  });
  if (agreed) later();
}
