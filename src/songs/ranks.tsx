import { createMemo, For, Repeat, Show } from "solid-js";
import type { ArtistRank, SongRank } from "../desktop/bindings";
import { fold } from "../organize/fold";
import { IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SearchField } from "../ui/components/field";
import { Icon } from "../ui/components/icon";
import { More } from "../ui/components/more";
import { Segmented } from "../ui/components/segmented";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { createKept } from "../ui/layout/kept-scroll";
import { songHref } from "./href";
import styles from "./ranks.module.css";

/** Rows a list shows before the person asks for more. */
const PAGE = 100;

type Sort = "count" | "recent" | "name";
const sorts: { value: Sort; label: string }[] = [
  { value: "count", label: "횟수" },
  { value: "recent", label: "최근" },
  { value: "name", label: "이름" },
];

const names = new Intl.Collator("ko-KR");

function matches(words: string[], ...texts: (string | null)[]) {
  const hay = fold(texts.filter(Boolean).join("\n"));
  return words.every((word) => hay.includes(word));
}

function wordsOf(query: string) {
  return fold(query).split(/\s+/).filter(Boolean);
}

/** A song ranking the person can search and sort. */
export function SongRanks(props: { songs: SongRank[]; onPlay: (key: string) => void }) {
  const [query, setQuery] = createKept("songs query", "");
  const [sort, setSort] = createKept<Sort>("songs sort", "count");
  const [shown, setShown] = createKept("songs shown", PAGE);
  const found = createMemo(() => {
    const words = wordsOf(query());
    const rows = props.songs.filter((song) => matches(words, song.title, song.artist));
    if (sort() === "recent")
      return rows.toSorted((a, b) => (b.last ?? "").localeCompare(a.last ?? ""));
    if (sort() === "name") return rows.toSorted((a, b) => names.compare(a.title, b.title));
    return rows;
  });
  return (
    <div class={styles.ranks}>
      <div class={styles.tools}>
        <div class={styles.search}>
          <SearchField
            label="노래 찾기"
            value={query()}
            onInput={(value) => {
              setQuery(value);
              setShown(PAGE);
            }}
          />
        </div>
        <Segmented label="정렬" value={sort()} options={sorts} onChange={setSort} />
      </div>
      <Show
        when={found().length > 0}
        fallback={
          <Empty icon="search" title="찾은 노래가 없어요">
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        }
      >
        <ol class={styles.list}>
          <For each={found().slice(0, shown())}>
            {(song, index) => (
              <SongRankRow song={song} place={index() + 1} onPlay={() => props.onPlay(song.key)} />
            )}
          </For>
        </ol>
        <More shown={shown()} total={found().length} onMore={() => setShown(shown() + PAGE)} />
      </Show>
    </div>
  );
}

/** One song with its count, which opens its page. */
export function SongRankRow(props: {
  song: SongRank;
  place: number;
  /** Shows the change from the previous 30 days instead of the total. */
  trend?: boolean;
  onPlay: () => void;
}) {
  const change = () => props.song.recent - props.song.previous;
  return (
    <li class={styles.row}>
      <span class={styles.place}>{props.place}</span>
      <a class={styles.text} href={songHref(props.song.key)}>
        <span class={styles.title}>{props.song.title}</span>
        <span class={styles.meta}>{props.song.artist}</span>
      </a>
      <Show when={props.trend} fallback={<span class={styles.count}>{props.song.count}회</span>}>
        <span class={styles.count}>
          {props.song.recent}회
          <Show when={change() !== 0}>
            <span class={styles.change}>
              <Icon name={change() > 0 ? "arrowUp" : "arrowDown"} size={12} />
              {Math.abs(change())}
            </span>
          </Show>
        </span>
      </Show>
      <IconButton icon="play" label="노래 모드로 재생" size="sm" onClick={props.onPlay} />
    </li>
  );
}

/** Artists the person can search. */
export function ArtistRanks(props: { artists: ArtistRank[] }) {
  const [query, setQuery] = createKept("artists query", "");
  const [shown, setShown] = createKept("artists shown", PAGE);
  const found = createMemo(() => {
    const words = wordsOf(query());
    return props.artists.filter((artist) => matches(words, artist.name));
  });
  return (
    <div class={styles.ranks}>
      <div class={styles.tools}>
        <div class={styles.search}>
          <SearchField
            label="아티스트 찾기"
            value={query()}
            onInput={(value) => {
              setQuery(value);
              setShown(PAGE);
            }}
          />
        </div>
      </div>
      <Show
        when={found().length > 0}
        fallback={
          <Empty icon="search" title="찾은 아티스트가 없어요">
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        }
      >
        <ol class={styles.list}>
          <For each={found().slice(0, shown())}>
            {(artist, index) => (
              <li class={styles.row}>
                <span class={styles.place}>{index() + 1}</span>
                <span class={styles.text}>
                  <span class={styles.title}>{artist.name}</span>
                  <span class={styles.meta}>{artist.songs}곡</span>
                </span>
                <span class={styles.count}>{artist.count}회</span>
              </li>
            )}
          </For>
        </ol>
        <More shown={shown()} total={found().length} onMore={() => setShown(shown() + PAGE)} />
      </Show>
    </div>
  );
}

/** Holds the places of ranked songs while a first load runs. */
export function RanksSkeleton() {
  return (
    <div class={[styles.list, skeleton.place]} aria-hidden="true">
      <Repeat count={5}>
        {() => (
          <div class={styles.row}>
            <span class={styles.place} />
            <span class={styles.text}>
              <span class={styles.title}>
                <Bar width="40%" />
              </span>
              <span class={styles.meta}>
                <Bar width="20%" />
              </span>
            </span>
            <span class={styles.count}>
              <Bar width="28px" />
            </span>
          </div>
        )}
      </Repeat>
    </div>
  );
}
