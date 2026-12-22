import { createMemo, Errored, For, Loading, Match, Show, Switch } from "solid-js";
import type { ChannelId, ChannelStats } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { SingingTiles } from "../songs/facts";
import { playSong } from "../songs/play";
import { ArtistRanks, RanksSkeleton, SongRankRow, SongRanks } from "../songs/ranks";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { SectionHead } from "../ui/components/heading";
import { Segmented } from "../ui/components/segmented";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { createKept } from "../ui/layout/kept-scroll";
import styles from "./channel-stats.module.css";

type List = "songs" | "artists";
const lists: { value: List; label: string }[] = [
  { value: "songs", label: "노래" },
  { value: "artists", label: "아티스트" },
];

/** The channel's singing, its repertoire and the artists it sings. */
export function ChannelStatsTab(props: { channel: ChannelId; library: LibrarySource }) {
  const stats = createMemo(() => props.library.channelSongs(props.channel));
  return (
    <Errored
      fallback={(error, retry) => (
        <Alert
          tone="danger"
          title="통계를 불러오지 못했어요"
          action={<Button onClick={retry}>다시 시도</Button>}
        >
          <ErrorText error={error()} />
        </Alert>
      )}
    >
      <Loading on={props.channel} fallback={<StatsSkeleton />}>
        <Show when={stats()}>{(found) => <Stats stats={found()} library={props.library} />}</Show>
      </Loading>
    </Errored>
  );
}

/** Either list of songs can come first, so its title waits with it. */
export function StatsSkeleton() {
  return (
    <div class={styles.stats} role="status" aria-label="통계 불러오는 중">
      <SingingTiles />
      <section>
        <div class={skeleton.place}>
          <SectionHead>
            <Bar width="96px" />
          </SectionHead>
        </div>
        <div class={styles.trending}>
          <RanksSkeleton />
        </div>
      </section>
    </div>
  );
}

function Stats(props: { stats: ChannelStats; library: LibrarySource }) {
  const [list, setList] = createKept<List>("statistics list", "songs");
  const play = (key: string) => void playSong(props.library, key);
  return (
    <div class={styles.stats}>
      <SingingTiles singing={props.stats.singing} />
      <Show
        when={props.stats.songs.length > 0}
        fallback={
          <Empty icon="music" title="아직 부른 노래가 없어요">
            세트리스트가 모이면 여기에 나타나요.
          </Empty>
        }
      >
        <Show when={props.stats.trending.length > 0}>
          <section aria-label="요즘 부른 노래">
            <SectionHead note="최근 30일">요즘 부른 노래</SectionHead>
            <ol class={styles.trending}>
              <For each={props.stats.trending}>
                {(song, index) => (
                  <SongRankRow
                    song={song}
                    place={index() + 1}
                    trend
                    onPlay={() => play(song.key)}
                  />
                )}
              </For>
            </ol>
          </section>
        </Show>
        <section aria-label="순위">
          <SectionHead
            action={<Segmented label="순위" value={list()} options={lists} onChange={setList} />}
          >
            {list() === "songs" ? "레퍼토리" : "아티스트"}
          </SectionHead>
          <div class={styles.ranks}>
            <Switch>
              <Match when={list() === "songs"}>
                <SongRanks songs={props.stats.songs} onPlay={play} />
              </Match>
              <Match when={list() === "artists"}>
                <ArtistRanks artists={props.stats.artists} />
              </Match>
            </Switch>
          </div>
        </section>
      </Show>
    </div>
  );
}
