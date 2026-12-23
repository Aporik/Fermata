import { toast } from "@ui-sdk/solid/toast";
import { createMemo, createSignal, Errored, For, Loading, Show, useContext } from "solid-js";
import { ChannelAvatar } from "../channels/channel-avatar";
import type { ItemId, LibraryItem, Performance, SongPage, SongStream } from "../desktop/bindings";
import { searchHref } from "../library/search";
import type { LibrarySource } from "../library/source";
import { listen, performanceEntries } from "../listen/entries";
import { exportTo } from "../player/clips/export";
import { SongExportDialog, type Performance as Extracted } from "../player/clips/song-export";
import { ITEM_CLOCK } from "../player/setlists/source";
import type { PlayerSource } from "../player/source";
import { rowKey, trackKey, tracksOf } from "../player/tracks";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText, toastError } from "../ui/components/error-text";
import { Icon, type IconName } from "../ui/components/icon";
import { MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { Bar } from "../ui/components/skeleton";
import { formatClock } from "../ui/format";
import { ListPage, ListPageSkeleton } from "../ui/layout/list-page";
import { Page, Panel } from "../ui/layout/panel";
import { VideoRow } from "../ui/layout/video-row";
import { PublishedDate, SavedMark } from "../videos/published-date";
import { Videos, videoStatus } from "../videos/video-actions";
import { lineTime, watchHref } from "./href";
import { TrendBars } from "./trend";
import styles from "./song-screen.module.css";

/** Everything the Archive holds of one song, and song mode over its performances. */
export function SongScreen(props: {
  songKey: string;
  library: LibrarySource;
  player: PlayerSource;
}) {
  const page = createMemo(() => props.library.song(props.songKey));
  return (
    <Panel>
      <Errored
        fallback={(error, retry) => (
          <Page>
            <Alert
              tone="danger"
              title="노래를 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          </Page>
        )}
      >
        <Loading
          on={props.songKey}
          fallback={
            <ListPageSkeleton
              label="노래 불러오는 중"
              kind={songList}
              meta={
                <>
                  <Bar width="96px" />
                  <Bar width="64px" />
                  <Bar width="120px" />
                </>
              }
              actions={
                <Button icon="play" variant="primary" disabled>
                  모두 재생
                </Button>
              }
            />
          }
        >
          <Show
            when={page()}
            fallback={
              <Page>
                <Empty icon="music" title="부른 기록이 없어요" />
              </Page>
            }
          >
            {(found) => <Song page={found()} library={props.library} player={props.player} />}
          </Show>
        </Loading>
      </Errored>
    </Panel>
  );
}

const songList = { label: "노래", href: searchHref({ tab: "songs" }) };

/** The performance being extracted, as found on its item's bar. */
interface Extracting {
  item: ItemId;
  video: boolean;
  song: Extracted;
}

function Song(props: { page: SongPage; library: LibrarySource; player: PlayerSource }) {
  const imageOf = (item: LibraryItem) => props.library.thumbnailUrl(item);
  const entries = createMemo(() => performanceEntries(props.page, imageOf));
  const [extracting, setExtracting] = createSignal<Extracting>();
  const first = () => props.page.streams.find((stream) => stream.item.id === props.page.first);

  const several = () => props.page.channels.length > 1;

  /** Starts song mode over every playable performance, at this one. */
  function play(item: ItemId, performance: Performance) {
    const key = rowKey(performance.key);
    const at = entries().findIndex((entry) => entry.item === item && entry.key === key);
    if (at >= 0) listen(entries(), at);
  }

  async function extract(item: ItemId, performance: Performance) {
    try {
      const [playable, view] = await Promise.all([
        props.player.playable(item),
        props.player.setlists.view(item, ITEM_CLOCK),
      ]);
      const key = rowKey(performance.key);
      const track = tracksOf(view.tracks).find((candidate) => trackKey(candidate) === key);
      const row = view.rows.find((candidate) => rowKey(candidate.key) === key);
      if (!track || !row) {
        toast.error("이 공연을 영상에서 찾지 못했어요.");
        return;
      }
      setExtracting({ item, video: playable.video, song: { row, track } });
    } catch (error) {
      toastError("추출을 준비하지 못했어요.", error);
    }
  }

  return (
    <ListPage
      image={props.page.streams[0] ? imageOf(props.page.streams[0].item) : undefined}
      kind={songList}
      name={props.page.title}
      count={`${props.page.count}회`}
      meta={
        <>
          <Show when={props.page.artist}>{(artist) => <span>{artist()}</span>}</Show>
          <Show when={props.page.length}>
            {(length) => <span>원곡 {formatClock(length())}</span>}
          </Show>
          <Show when={first()}>
            {(stream) => (
              <span>
                첫 공연 <PublishedDate published={stream().item.published} />
              </span>
            )}
          </Show>
          <ul class={styles.channels} aria-label="채널별 횟수">
            <For each={props.page.channels}>
              {(count) => (
                <li>
                  <a class={styles.channel} href={`#channel/${count.channel.id}`}>
                    <ChannelAvatar channel={count.channel.id} name={count.channel.name} size="sm" />
                    <span class={styles.channelName}>{count.channel.name}</span>
                  </a>
                  <Show when={several()}>
                    <span>{count.count}회</span>
                  </Show>
                </li>
              )}
            </For>
          </ul>
          <Show when={props.page.trend.recent + props.page.trend.previous > 0}>
            <div class={styles.trend}>
              <TrendBars trend={props.page.trend} />
            </div>
          </Show>
        </>
      }
      actions={
        <Button
          icon="play"
          variant="primary"
          disabled={entries().length === 0}
          onClick={() => listen(entries())}
        >
          모두 재생
        </Button>
      }
    >
      <ol class={styles.list}>
        <For each={props.page.streams}>
          {(stream, index) => (
            <StreamRow
              stream={stream}
              place={index() + 1}
              channel={several()}
              image={imageOf(stream.item)}
              onPlay={(performance) => play(stream.item.id, performance)}
              onExtract={(performance) => void extract(stream.item.id, performance)}
            />
          )}
        </For>
      </ol>
      <SongExportDialog
        song={extracting()?.song}
        duration={Infinity}
        position={() => extracting()?.song.track.start ?? 0}
        video={extracting()?.video ?? false}
        onClose={() => setExtracting(undefined)}
        onExport={(range, mode) => {
          const item = extracting()?.item;
          if (!item) return;
          void exportTo({
            source: props.player,
            item,
            target: { kind: "song", id: crypto.randomUUID(), ...range },
            name: range.title,
            mode,
          });
        }}
      />
    </ListPage>
  );
}

const clock = (performance: Performance | undefined) => {
  const time = performance ? lineTime(performance) : null;
  return time === null ? undefined : formatClock(time);
};

/** Does `label` to one of `performances`. Several share one submenu, by their time. */
function PerformanceItems(props: {
  icon: IconName;
  label: string;
  performances: Performance[];
  /** Says which one it is, where the stream has several. */
  time?: (performance: Performance) => string | undefined;
  onSelect: (performance: Performance) => void;
}) {
  const items = (name: (time: string | undefined) => string) => (
    <For each={props.performances}>
      {(performance) => (
        <MenuItem
          icon={props.icon}
          disabled={performance.play === null}
          onSelect={() => props.onSelect(performance)}
        >
          {name(props.time?.(performance))}
        </MenuItem>
      )}
    </For>
  );
  return (
    <Show
      when={props.performances.length > 1}
      fallback={items((time) => (time ? `${props.label} ${time}` : props.label))}
    >
      <MenuSub icon={props.icon} label={props.label}>
        {items((time) => time ?? "시간 없음")}
      </MenuSub>
    </Show>
  );
}

/** A stream and its performances of the song, by start. */
function StreamRow(props: {
  stream: SongStream;
  place: number;
  /** Names the channel, on a page that several channels share. */
  channel: boolean;
  image?: string;
  onPlay: (performance: Performance) => void;
  onExtract: (performance: Performance) => void;
}) {
  const item = () => props.stream.item;
  const performances = () => props.stream.performances;
  const playable = () => performances().filter((performance) => performance.play !== null);
  const watch = () => watchHref(item(), performances()[0]);
  const several = () => performances().length > 1;
  const videos = useContext(Videos);
  return (
    <VideoRow
      size="row"
      lead={<span class={styles.place}>{props.place}</span>}
      title={item().title}
      image={props.image}
      status={videoStatus(videos, item())}
      dim={playable().length === 0}
      badge={
        several() || clock(performances()[0]) === undefined ? undefined : (
          <>
            <Icon name="play" size={13} />
            {clock(performances()[0])}
          </>
        )
      }
      onOpen={() => {
        const performance = playable()[0];
        if (performance) props.onPlay(performance);
      }}
      meta={
        <>
          <Show when={props.channel}>
            <span>{item().channelName}</span>
          </Show>
          <PublishedDate published={item().published} />
          <SavedMark saved={item().media === "saved"} />
          <Show when={several()}>
            <span class={styles.times}>
              <For each={performances()}>
                {(performance) => (
                  <button
                    type="button"
                    class={styles.time}
                    disabled={performance.play === null}
                    onClick={() => props.onPlay(performance)}
                  >
                    {clock(performance) ?? "시간 없음"}
                  </button>
                )}
              </For>
            </span>
          </Show>
        </>
      }
      menu={() => (
        <>
          <PerformanceItems
            icon="music"
            label="노래 모드로 재생"
            performances={performances()}
            time={several() ? clock : undefined}
            onSelect={props.onPlay}
          />
          <PerformanceItems
            icon="download"
            label="이 곡 추출"
            performances={performances().filter((performance) => performance.play === "local")}
            time={several() ? clock : undefined}
            onSelect={props.onExtract}
          />
          <Show when={watch()}>
            {(href) => (
              <>
                <MenuSeparator />
                <MenuItem icon="film" onSelect={() => (location.hash = href().slice(1))}>
                  원본 방송으로 보기
                </MenuItem>
              </>
            )}
          </Show>
        </>
      )}
    />
  );
}
