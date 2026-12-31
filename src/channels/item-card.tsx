import { Show, useContext, type ComponentProps } from "solid-js";
import type { ChannelId, ChannelItemView } from "../desktop/bindings";
import type { Downloads } from "../downloads/downloads";
import { itemBadge } from "../downloads/step";
import type { Live } from "../live/live";
import { broadcastPlay, channelPlay } from "../player/playlist/entries";
import { playHref } from "../player/playlist/playlist";
import { shortHref } from "../shorts/channel-shorts";
import type { Status, StatusBadge } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { VideoCard } from "../ui/layout/video-card";
import { HiddenMark, MembersMark, PublishedDate, SavedMark } from "../videos/published-date";
import { channelVideo, Videos, watchedPart } from "../videos/video-actions";
import { VideoMenuItems } from "../videos/video-menu";
import styles from "./item-card.module.css";

/** One item with its save or recording state and its menu. */
export function ItemCard(props: {
  item: ChannelItemView;
  downloads: Downloads;
  live: Live;
  thumbnailUrl: (item: ChannelItemView) => string | undefined;
  /** Runs before the card opens Watch or the Shorts feed, which go through the list. */
  onWatch?: () => void;
  /** Names the owner, for lists that mix channels. */
  channel?: { id: ChannelId; name: string };
  /** Takes the place of the item's own state, and keeps what the tooltip says about that. */
  status?: Status;
  /** Takes the place of the length. */
  badge?: string;
  /** Shows the date with its time, or leaves out the date and whether the item is saved. */
  date?: "timed" | "hidden";
  /** A short card leaves out the date and the length, and opens the Shorts feed. */
  shape?: "card" | "short";
  /** Set while the list selects. */
  selection?: ComponentProps<typeof VideoCard>["selection"];
}) {
  const videos = useContext(Videos);
  const hidden = () => videos.hidden.has(props.item.id);
  const recording = () => props.live.recording(props.item.id);
  const status = (): Status | StatusBadge | undefined => {
    const badge = itemBadge(props.downloads, props.live, props.item.id);
    if (props.status) return { status: props.status, detail: badge?.detail };
    if (badge) return badge;
    if (props.item.airing) return props.item.airing === "live" ? "live" : "scheduled";
    return props.item.missingMedia ? "fileMissing" : undefined;
  };
  const broadcast = () => broadcastPlay(props.item, recording());
  const href = () => {
    const alone = broadcast();
    if (alone) return playHref(alone);
    const found = channelPlay(props.item, false);
    if (!found) return undefined;
    return props.shape === "short" ? shortHref(found.item) : playHref(found);
  };
  const duration = () =>
    props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds);
  return (
    <VideoCard
      title={props.item.title}
      image={props.thumbnailUrl(props.item)}
      shape={props.shape}
      selection={props.selection}
      upright={props.item.tab === "shorts"}
      badge={props.badge ?? (props.item.tab === "shorts" ? undefined : duration())}
      watched={watchedPart(props.item)}
      status={status()}
      dim={hidden()}
      href={href()}
      onFollow={broadcast() ? undefined : props.onWatch}
      menu={() => <VideoMenuItems video={channelVideo(props.item)} />}
      meta={
        props.shape === "short" ? (
          hidden() && <HiddenMark item={props.item.id} />
        ) : (
          <>
            <Show when={props.channel}>
              {(channel) => (
                <a class={styles.channel} href={`#channel/${channel().id}`}>
                  {channel().name}
                </a>
              )}
            </Show>
            <Show when={props.date !== "hidden"}>
              <PublishedDate published={props.item.published} timed={props.date === "timed"} />
            </Show>
            <MembersMark members={props.item.members} />
            <HiddenMark item={props.item.id} />
            <Show when={props.date !== "hidden"}>
              <SavedMark saved={props.item.hasMedia && !props.item.missingMedia} />
            </Show>
          </>
        )
      }
    />
  );
}
