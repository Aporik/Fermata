import { Match, Show, Switch, type ComponentProps } from "solid-js";
import type { ChannelId, ChannelItemView, DownloadStatusDto } from "../desktop/bindings";
import { describe } from "../downloads/describe";
import type { Downloads } from "../downloads/downloads";
import { itemStep } from "../downloads/step";
import { BroadcastBar } from "../live/broadcast-bar";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import { channelPlay } from "../player/playlist/entries";
import { playHref } from "../player/playlist/playlist";
import type { Status } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { VideoCard } from "../ui/layout/video-card";
import { MembersMark, PublishedDate, SavedMark } from "../videos/published-date";
import { channelVideo, watchedPart } from "../videos/video-actions";
import { VideoMenuItems } from "../videos/video-menu";
import styles from "./item-card.module.css";

/** One item with its save or recording state and its menu. */
export function ItemCard(props: {
  item: ChannelItemView;
  downloads: Downloads;
  live: Live;
  thumbnailUrl: (item: ChannelItemView) => string | undefined;
  /** Runs before the card opens Watch, which a list that Watch plays through hears. */
  onWatch?: () => void;
  /** Names the owner, for lists that mix channels. */
  channel?: { id: ChannelId; name: string };
  /** A short card leaves out the date and the length. */
  shape?: "card" | "short";
  /** Set while the list selects. */
  selection?: ComponentProps<typeof VideoCard>["selection"];
}) {
  const step = () => itemStep(props.downloads, props.live, props.item.id);
  // The chat replay runs after the save ended, so it leaves the card saved.
  const chat = () => props.downloads.chat(props.item.id);
  const recording = () => props.live.recording(props.item.id);
  const status = (): Status | undefined => {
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
    return found ? playHref(found) : undefined;
  };
  const duration = () =>
    props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds);
  return (
    <VideoCard
      title={props.item.title}
      image={props.thumbnailUrl(props.item)}
      shape={props.shape}
      selection={props.selection}
      badge={props.shape === "short" ? undefined : duration()}
      watched={watchedPart(props.item)}
      status={status()}
      href={href()}
      onFollow={recordingNow() ? undefined : props.onWatch}
      menu={() => <VideoMenuItems video={channelVideo(props.item)} />}
      meta={
        props.shape === "short" ? undefined : (
          <>
            <Show when={props.channel}>
              {(channel) => (
                <a class={styles.channel} href={`#channel/${channel().id}`}>
                  {channel().name}
                </a>
              )}
            </Show>
            <PublishedDate published={props.item.published} />
            <MembersMark members={props.item.members} />
            <SavedMark saved={props.item.hasMedia && !props.item.missingMedia} />
          </>
        )
      }
      detail={
        step() || chat() || props.live.timeline(props.item.id) ? (
          <Switch>
            <Match when={step()}>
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
            <Match when={props.live.timeline(props.item.id)}>
              {(bar) => <BroadcastBar bar={bar()} />}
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
