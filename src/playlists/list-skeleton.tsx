import { PlayButtons } from "../player/playlist/play-buttons";
import { AvatarPlace } from "../ui/components/avatar";
import { IconButton } from "../ui/components/button";
import { Bar } from "../ui/components/skeleton";
import { ListPageSkeleton } from "../ui/layout/list-page";
import styles from "./playlists.module.css";

/** Holds the page of a playlist while it is read. */
export function PlaylistSkeleton(props: {
  /** A channel published it, so the page also says who and when it was last read. */
  published?: boolean;
}) {
  return (
    <ListPageSkeleton
      bar
      label="재생목록 불러오는 중"
      kind={{ label: "재생목록", href: "#playlists" }}
      meta={
        props.published ? (
          <>
            <span class={styles.publisher}>
              <AvatarPlace size="sm" />
              <Bar width="72px" />
            </span>
            <Bar width="128px" />
          </>
        ) : undefined
      }
      actions={
        <>
          <PlayButtons />
          <IconButton icon="more" label="재생목록 메뉴" variant="secondary" disabled />
        </>
      }
    />
  );
}
