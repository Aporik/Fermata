import { SingingMenuItem } from "../downloads/singing";
import { TranscriptMenuItem } from "../downloads/transcripts";
import { createMemo, Match, Show, Switch } from "solid-js";
import type {
  ChannelId,
  ChannelItemView,
  DownloadStatusDto,
  ItemId,
  RecordingStateDto,
} from "../desktop/bindings";
import { describe } from "../downloads/describe";
import type { Downloads } from "../downloads/downloads";
import { isRunning, offersChat, SaveMenuItems } from "../downloads/save-menu";
import { BroadcastBar } from "../live/broadcast-bar";
import { recordingDetail, describeRecording, recordingStatus } from "../live/describe";
import type { Live } from "../live/live";
import { FavoriteMark, OrganizeMenuItems } from "../organize/menu-items";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { channelPlay } from "../player/playlist/entries";
import { playHref } from "../player/playlist/playlist";
import { useOrganizer } from "../organize/organizer";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import type { Status } from "../ui/components/status";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { VideoCard } from "../ui/layout/video-card";
import { formatPublished } from "./date";
import styles from "./item-card.module.css";

/** One item with its save or recording state and its menu. */
export function ItemCard(props: {
  item: ChannelItemView;
  downloads: Downloads;
  live: Live;
  thumbnailUrl: (item: ChannelItemView) => string | undefined;
  /** Opens the saved file in the default player. */
  onOpen: (id: ItemId) => void;
  /** Runs before the card opens Watch, which a list that Watch plays through hears. */
  onWatch?: () => void;
  /** Names the owner, for lists that mix channels. */
  channel?: { id: ChannelId; name: string };
}) {
  const organizer = useOrganizer();
  const download = () => props.downloads.status(props.item.id);
  // The chat replay runs after the save ended, so it leaves the card saved.
  const job = () => download() ?? props.downloads.chat(props.item.id);
  const recording = () => props.live.recording(props.item.id);
  const capturing = () => capturingIn(props.live, props.item.id);
  const status = (): Status | undefined => {
    const current = download();
    if (current) return isRunning(current) ? "downloading" : "failed";
    const capture = recording();
    const captured = capture && recordingStatus(capture);
    if (captured) return captured;
    if (props.item.airing) return props.item.airing === "live" ? "live" : "scheduled";
    if (props.item.missingMedia) return "fileMissing";
    return props.item.hasMedia ? "saved" : undefined;
  };
  const playable = () => props.item.hasMedia && !props.item.missingMedia;
  const saveable = () => props.item.source?.provider === "youtube";
  const play = () => channelPlay(props.item, capturing());
  const online = () => play()?.online === true;
  /** Watch follows a broadcast while it is recorded, on its own and not within the list. */
  const recordingNow = () => recording()?.state === "recording";
  const href = () => {
    if (recordingNow()) return playHref({ item: props.item.id, online: false });
    const found = play();
    return found ? playHref(found) : undefined;
  };
  const duration = () =>
    props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds);
  return (
    <VideoCard
      title={props.item.title}
      image={props.thumbnailUrl(props.item)}
      badge={duration()}
      status={status()}
      href={href()}
      onFollow={recordingNow() ? undefined : props.onWatch}
      menu={
        organizer || saveable() || playable()
          ? () => (
              <>
                <Show when={playable()}>
                  <MultiviewMenuItem item={props.item.id} title={props.item.title} />
                </Show>
                <OrganizeMenuItems item={props.item.id} alone={!saveable() && !playable()} />
                <Show when={saveable()}>
                  <Show
                    when={capturing() && recording()}
                    fallback={
                      <SaveMenuItems
                        status={job()}
                        chat={offersChat(props.item.broadcast, job())}
                        onSave={(quality) => props.downloads.save(props.item.id, quality)}
                        onSaveChat={() => props.downloads.saveChat(props.item.id)}
                        onCancel={() =>
                          download()
                            ? props.downloads.cancel(props.item.id)
                            : props.downloads.cancelChat(props.item.id)
                        }
                      />
                    }
                  >
                    {(state) => (
                      <RecordingMenuItem
                        state={state()}
                        onEnd={() => props.downloads.cancel(props.item.id)}
                      />
                    )}
                  </Show>
                </Show>
                <Show when={props.item.hasMedia || online()}>
                  <SingingMenuItem item={props.item.id} title={props.item.title} />
                </Show>
                <Show when={props.item.hasMedia}>
                  <TranscriptMenuItem item={props.item.id} />
                </Show>
                <Show when={saveable() && (playable() || online())}>
                  <MenuSeparator />
                </Show>
                <Show when={online()}>
                  <MenuItem
                    icon="play"
                    onSelect={() => {
                      props.onWatch?.();
                      location.hash = `play/${props.item.id}/online`;
                    }}
                  >
                    온라인으로 재생
                  </MenuItem>
                </Show>
                <Show when={playable()}>
                  <MenuItem icon="play" onSelect={() => props.onOpen(props.item.id)}>
                    기본 플레이어로 열기
                  </MenuItem>
                </Show>
              </>
            )
          : undefined
      }
      meta={
        <>
          <FavoriteMark item={props.item.id} />
          <Show when={props.channel}>
            {(channel) => (
              <a class={styles.channel} href={`#channel/${channel().id}`}>
                {channel().name}
              </a>
            )}
          </Show>
          <PublishedDate item={props.item} />
        </>
      }
      detail={
        job() || recording() || props.live.timeline(props.item.id) ? (
          <Switch>
            <Match when={job()}>
              {(current) => (
                <span role="status" title={failureDetail(current())}>
                  {describe(current())}
                </span>
              )}
            </Match>
            <Match when={recording()}>
              {(state) => (
                <span role="status" title={recordingDetail(state())}>
                  {describeRecording(state())}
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

/** The item's stream is being recorded or waits to be. */
export function capturingIn(live: Live, item: ItemId) {
  const state = live.recording(item)?.state;
  return state === "waiting" || state === "recording" || state === "finalizing";
}

/** Ending a recording keeps what it received. One that received nothing is cancelled. */
function RecordingMenuItem(props: { state: RecordingStateDto; onEnd: () => void }) {
  return (
    <MenuItem
      icon="close"
      disabled={props.state.state === "finalizing"}
      onSelect={() => props.onEnd()}
    >
      {props.state.state === "waiting" ? "녹화 취소" : "녹화 끝내기"}
    </MenuItem>
  );
}

function PublishedDate(props: { item: ChannelItemView }) {
  const date = createMemo(() => formatPublished(props.item.published));
  return (
    <span>
      <Tooltip
        label={date().tooltip}
        render={(trigger) => (
          <span {...trigger} aria-label={date().label} tabindex={0} class={styles.date}>
            {date().label}
            <Show when={date().precision === "approximate"}>
              <span class={styles.estimate}>추정</span>
            </Show>
          </span>
        )}
      />
    </span>
  );
}

function failureDetail(status: DownloadStatusDto) {
  return status.state === "failed" ? status.detail : undefined;
}
