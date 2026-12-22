import { createContext } from "solid-js";
import type { ChannelItemView, ItemId, LibraryItem, Playable } from "../desktop/bindings";
import type { Downloads } from "../downloads/downloads";
import { itemStep } from "../downloads/step";
import type { Live } from "../live/live";
import type { Status } from "../ui/components/status";
import type { Deletion } from "./deletion";
import type { Hidden } from "./hidden";

/** What the menu of a video does and follows, the same on every screen. */
export interface VideoActions {
  downloads: Downloads;
  live: Live;
  hidden: Hidden;
  deletion: Deletion;
  /** Opens the saved file in the default player. */
  open: (item: ItemId) => Promise<void>;
  /** Opens the item folder in the file manager. */
  reveal: (item: ItemId) => Promise<void>;
  /** Opens the video on YouTube in the browser. */
  browse: (video: string) => Promise<void>;
}

export const Videos = createContext<VideoActions>();

/** A video as its menu needs it, wherever it is listed. */
export type Video = Pick<LibraryItem, "id" | "title" | "media" | "broadcast"> & {
  /** The YouTube video ID. */
  youtube: string | null;
  /** A listing shows it live or upcoming, so nothing of it can be analyzed yet. */
  airing: boolean;
};

function youtubeId(source: LibraryItem["source"]) {
  return source?.provider === "youtube" ? source.id : null;
}

export function channelVideo(item: ChannelItemView): Video {
  const { id, title } = item;
  const broadcast = item.tab === "live";
  const media = item.missingMedia ? "fileMissing" : item.hasMedia ? "saved" : "metadataOnly";
  const airing = item.airing !== null;
  return { id, title, media, broadcast, youtube: youtubeId(item.source), airing };
}

export function libraryVideo(item: LibraryItem): Video {
  const { id, title, media, broadcast } = item;
  return { id, title, media, broadcast, youtube: youtubeId(item.source), airing: false };
}

export function playableVideo(id: ItemId, playable: Playable): Video {
  const { title, media, youtube, broadcast } = playable;
  return { id, title, media, broadcast, youtube, airing: false };
}

/**
 * The badge over a listed video: what saving it does now, or that its file is gone. A saved video
 * has a mark beside its date instead.
 */
export function videoStatus(videos: VideoActions, video: Pick<Video, "id" | "media">) {
  const step = itemStep(videos.downloads, videos.live, video.id);
  if (step) return step.status;
  return video.media === "fileMissing" ? ("fileMissing" satisfies Status) : undefined;
}

/** The part a thumbnail shows as watched, from 0 to 1. */
export function watchedPart(item: Pick<LibraryItem, "watched">) {
  return item.watched === null ? undefined : item.watched / 100;
}
