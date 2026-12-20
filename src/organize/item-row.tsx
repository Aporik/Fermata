import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import type { LibraryItem } from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import type { LibrarySource } from "../library/source";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import { formatClock } from "../ui/format";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { libraryHref, libraryPlay } from "../player/playlist/entries";
import { VideoRow } from "../ui/layout/video-row";
import { FavoriteMark, OrganizeMenuItems } from "./menu-items";

/** One item of a collection or of the favorites. `children` take it out of that list. */
export function ItemRow(props: {
  item: LibraryItem;
  library: LibrarySource;
  /** The place in the list, with a `DragHandle` when rows can move. */
  lead?: JSX.Element;
  onProblem: (error: unknown) => void;
  /** Runs before the row opens Watch, which a list that Watch plays through hears. */
  onFollow?: () => void;
  children?: JSX.Element;
}) {
  const playable = () => props.item.media === "saved";
  return (
    <VideoRow
      size="row"
      lead={props.lead}
      title={props.item.title}
      href={libraryHref(props.item)}
      onFollow={libraryPlay(props.item) ? props.onFollow : undefined}
      image={props.library.thumbnailUrl(props.item)}
      badge={
        props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds)
      }
      meta={
        <>
          <FavoriteMark item={props.item.id} />
          <span>{props.item.channelName}</span>
          <span>{formatPublished(props.item.published).label}</span>
        </>
      }
      menu={() => (
        <>
          <Show when={playable()}>
            <MultiviewMenuItem item={props.item.id} title={props.item.title} />
          </Show>
          <OrganizeMenuItems item={props.item.id} />
          <Show when={playable()}>
            <MenuItem
              icon="play"
              onSelect={() => void props.library.open(props.item.id).catch(props.onProblem)}
            >
              기본 플레이어로 열기
            </MenuItem>
          </Show>
          <MenuItem
            icon="folder"
            onSelect={() => void props.library.reveal(props.item.id).catch(props.onProblem)}
          >
            폴더 열기
          </MenuItem>
          <Show when={props.children}>
            <MenuSeparator />
            {props.children}
          </Show>
        </>
      )}
    />
  );
}
