import type { ComponentProps, JSX } from "@solidjs/web";
import { useContext } from "solid-js";
import type { LibraryItem } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { formatClock } from "../ui/format";
import { libraryHref, libraryPlay } from "../player/playlist/entries";
import { VideoRow } from "../ui/layout/video-row";
import { HiddenMark, PublishedDate, SavedMark } from "../videos/published-date";
import { libraryVideo, Videos, videoStatus, watchedPart } from "../videos/video-actions";
import { VideoMenuItems } from "../videos/video-menu";

/** One item of the person's own list. `children` take it out of that list. */
export function ItemRow(props: {
  item: LibraryItem;
  library: LibrarySource;
  /** The place in the list, with a `DragHandle` when rows can move. */
  lead?: JSX.Element;
  /** Runs before the row opens Watch, which a list that Watch plays through hears. */
  onFollow?: () => void;
  selection?: ComponentProps<typeof VideoRow>["selection"];
  virtual?: ComponentProps<typeof VideoRow>["virtual"];
  children?: JSX.Element;
}) {
  const videos = useContext(Videos);
  return (
    <VideoRow
      size="row"
      lead={props.lead}
      selection={props.selection}
      virtual={props.virtual}
      title={props.item.title}
      href={libraryHref(props.item)}
      onFollow={libraryPlay(props.item) ? props.onFollow : undefined}
      image={props.library.thumbnailUrl(props.item)}
      status={videoStatus(videos, props.item)}
      dim={videos.hidden.has(props.item.id)}
      watched={watchedPart(props.item)}
      badge={
        props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds)
      }
      meta={
        <>
          <span>{props.item.channelName}</span>
          <PublishedDate published={props.item.published} />
          <HiddenMark item={props.item.id} />
          <SavedMark saved={props.item.media === "saved"} />
        </>
      }
      menu={() => (
        <VideoMenuItems video={libraryVideo(props.item)}>{props.children}</VideoMenuItems>
      )}
    />
  );
}
