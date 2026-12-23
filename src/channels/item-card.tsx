import { Match, Show, Switch, useContext, type ComponentProps } from "solid-js";
import type { ChannelId, ChannelItemView, DownloadStatusDto } from "../desktop/bindings";
import { describe } from "../downloads/describe";
import type { Downloads } from "../downloads/downloads";
import { itemStep } from "../downloads/step";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import { channelPlay } from "../player/playlist/entries";
import { playHref } from "../player/playlist/playlist";
import { shortHref } from "../shorts/channel-shorts";
import { statuses, type Status } from "../ui/components/status";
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
  /** Takes the place of the item's own state. */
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
  const step = () => itemStep(props.downloads, props.live, props.item.id);
  /** The state, where it says more than its badge. */
  const said = () => {
    const current = step();
    if (!current || current.status === "recordWaiting") return undefined;
    return current.label === statuses[current.status].label ? undefined : current;
  };
  // The chat replay runs after the save ended, so it leaves the card saved.
  const chat = () => props.downloads.chat(props.item.id);
  const recording = () => props.live.recording(props.item.id);
  const status = (): Status | undefined => {
    if (props.status) return props.status;
    const current = step();
    if (current) return current.status;
    if (props.item.airing) return props.item.airing === "live" ? "live" : "scheduled";
    return props.item.missingMedia ? "fileMissing" : undefined;
  };
  /** Watch follows a broadcast while it is recorded, on its own and not within the list. */
  const recordingNow = () => recording()?.state === "recording";
  const href = () => {
    if (recordingNow()) return playHref({ item: props.item.id, online: false });
    const found = channelPlay(props.item, isOpen(recording()));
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
      onFollow={recordingNow() ? undefined : props.onWatch}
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
      detail={
        said() || chat() ? (
          <Switch>
            <Match when={said()}>
              {(current) => (
                <span role="status" title={current().detail}>
                  {current().label}
                </span>
              )}
            </Match>
            <Match when={chat()}>
              {(current) => (
                <span role="status" title={failureDetail(current())}>
                  {describe(current())}
                </span>
              )}
            </Match>
          </Switch>
        ) : undefined
      }
    />
  );
}

function failureDetail(status: DownloadStatusDto) {
  return status.state === "failed" ? status.detail : undefined;
}
