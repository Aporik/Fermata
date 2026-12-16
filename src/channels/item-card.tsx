import { createMemo, Show } from "solid-js";
import type {
  Airing,
  ChannelId,
  ChannelItemView,
  DownloadStatusDto,
  ItemId,
} from "../desktop/bindings";
import { describe } from "../downloads/describe";
import type { Downloads } from "../downloads/downloads";
import { isRunning, SaveMenuItems } from "../downloads/save-menu";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import type { Status } from "../ui/components/status";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { VideoCard } from "../ui/layout/video-card";
import { formatPublished } from "./date";
import styles from "./item-card.module.css";

/** One item with its save state and save menu. */
export function ItemCard(props: {
  item: ChannelItemView;
  downloads: Downloads;
  thumbnailUrl: (item: ChannelItemView) => string | undefined;
  onOpen: (id: ItemId) => void;
  /** Names the owner, for lists that mix channels. */
  channel?: { id: ChannelId; name: string };
  airing?: Airing | null;
}) {
  const download = () => props.downloads.status(props.item.id);
  const status = (): Status | undefined => {
    const current = download();
    if (current) return isRunning(current) ? "downloading" : "failed";
    if (props.airing) return props.airing === "live" ? "live" : "scheduled";
    return props.item.missingMedia ? "fileMissing" : props.item.hasMedia ? "saved" : undefined;
  };
  const playable = () => props.item.hasMedia && !props.item.missingMedia;
  const saveable = () => props.item.source?.provider === "youtube";
  const duration = () =>
    props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds);
  return (
    <VideoCard
      title={props.item.title}
      image={props.thumbnailUrl(props.item)}
      badge={duration()}
      status={status()}
      onOpen={playable() ? () => props.onOpen(props.item.id) : undefined}
      menu={
        saveable() || playable()
          ? () => (
              <>
                <Show when={saveable()}>
                  <SaveMenuItems
                    status={download()}
                    onSave={(quality) => props.downloads.save(props.item.id, quality)}
                    onSaveChat={() => props.downloads.saveChat(props.item.id)}
                    onCancel={() => props.downloads.cancel(props.item.id)}
                  />
                </Show>
                <Show when={saveable() && playable()}>
                  <MenuSeparator />
                </Show>
                <Show when={playable()}>
                  <MenuItem icon="play" onSelect={() => props.onOpen(props.item.id)}>
                    열기
                  </MenuItem>
                </Show>
              </>
            )
          : undefined
      }
      meta={
        <>
          <Show when={props.channel}>
            {(channel) => (
              <a class={styles.channel} href={`#channel/${channel().id}`}>
                {channel().name}
              </a>
            )}
          </Show>
          <PublishedDate item={props.item} />
          <Show when={download()}>
            {(current) => (
              <span role="status" title={failureDetail(current())}>
                {describe(current())}
              </span>
            )}
          </Show>
        </>
      }
    />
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
