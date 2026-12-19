import { createMemo, createSignal, For, Show } from "solid-js";
import type { ArtistRank, SongRank } from "../desktop/bindings";
import { fold } from "../organize/fold";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SearchField } from "../ui/components/field";
import { Icon } from "../ui/components/icon";
import { Segmented } from "../ui/components/segmented";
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

type Scope = "all" | "shared" | "unique";
const scopes: { value: Scope; label: string }[] = [
  { value: "all", label: "전체" },
  { value: "shared", label: "여러 채널" },
  { value: "unique", label: "한 채널" },
];

const names = new Intl.Collator("ko-KR");

function matches(words: string[], ...texts: (string | null)[]) {
  const hay = fold(texts.filter(Boolean).join("\n"));
  return words.every((word) => hay.includes(word));
}

function wordsOf(query: string) {
  return fold(query).split(/\s+/).filter(Boolean);
}

/** A song ranking the person can search and sort. `scoped` filters by how many channels sang it. */
export function SongRanks(props: {
  songs: SongRank[];
  scoped?: boolean;
  onPlay: (key: string) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [sort, setSort] = createSignal<Sort>("count");
  const [scope, setScope] = createSignal<Scope>("all");
  const [shown, setShown] = createSignal(PAGE);
  const found = createMemo(() => {
    const words = wordsOf(query());
    const rows = props.songs.filter(
      (song) =>
        (scope() === "all" || (scope() === "shared") === song.channels > 1) &&
        matches(words, song.title, song.artist),
    );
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
        <Show when={props.scoped}>
          <Segmented label="부른 채널" value={scope()} options={scopes} onChange={setScope} />
        </Show>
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
              <SongRankRow
                song={song}
                place={index() + 1}
                detail={
                  props.scoped
                    ? (song.only?.name ?? (song.channels > 1 ? `채널 ${song.channels}곳` : null))
                    : null
                }
                onPlay={() => props.onPlay(song.key)}
              />
            )}
          </For>
        </ol>
        <More shown={shown()} total={found().length} onMore={() => setShown((n) => n + PAGE)} />
      </Show>
    </div>
  );
}

function More(props: { shown: number; total: number; onMore: () => void }) {
  return (
    <Show when={props.total > props.shown}>
      <div class={styles.more}>
        <Button size="sm" onClick={props.onMore}>
          더 보기 ({props.total - props.shown})
        </Button>
      </div>
    </Show>
  );
}

/** One song with its count, which opens its page. */
export function SongRankRow(props: {
  song: SongRank;
  place: number;
  /** A fact after the artist. */
  detail?: string | null;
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
        <span class={styles.meta}>
          {[props.song.artist, props.detail].filter(Boolean).join(" · ")}
        </span>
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
  const [query, setQuery] = createSignal("");
  const [shown, setShown] = createSignal(PAGE);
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
        <More shown={shown()} total={found().length} onMore={() => setShown((n) => n + PAGE)} />
      </Show>
    </div>
  );
}
