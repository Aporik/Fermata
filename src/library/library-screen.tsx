import type { JSX } from "@solidjs/web";
import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, Errored, For, Loading, Show, useContext } from "solid-js";
import { ChannelAvatar } from "../channels/channel-avatar";
import { channelHref } from "../channels/route";
import type {
  ChannelId,
  LibraryItem,
  LibraryPlaylist,
  LibraryPost,
  LibraryResults,
  SongHit,
  SongResults,
  SungLine,
  TextPart,
  TranscriptHit,
  TranscriptResults,
} from "../desktop/bindings";
import { lineEntries, listen } from "../listen/entries";
import { libraryPlay, searchContext } from "../player/playlist/entries";
import { follow, playHref } from "../player/playlist/playlist";
import { PostsSkeleton } from "../posts/post-card";
import { lineTime, watchHref } from "../songs/href";
import { SongPageItems } from "../songs/menu-items";
import { Alert } from "../ui/components/alert";
import { AvatarPlace } from "../ui/components/avatar";
import { Button, ButtonPlace } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { PageTitle } from "../ui/components/heading";
import { Icon, type IconName } from "../ui/components/icon";
import { LineTabs } from "../ui/components/line-tabs";
import { MenuItem } from "../ui/components/menu";
import { Bar } from "../ui/components/skeleton";
import { formatClock, formatVotes } from "../ui/format";
import { ControlBarSkeleton, ListArea } from "../ui/layout/list-bar";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRow, ResultRowsSkeleton } from "../ui/layout/result-row";
import { HiddenMark, PublishedDate, SavedMark } from "../videos/published-date";
import { libraryVideo, Videos, videoStatus, watchedPart } from "../videos/video-actions";
import { VideoMenuItems } from "../videos/video-menu";
import { searchTabs, type Search, type SearchTab } from "./search";
import { SearchBar } from "./search-bar";
import type { LibrarySource } from "./source";
import { createKept } from "../ui/layout/kept-scroll";
import styles from "./library-screen.module.css";

function formatDay(iso: string) {
  const date = new Date(iso);
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

function pollShare(percentage: string | null) {
  if (!percentage) return "0%";
  return /^\d+(?:\.\d+)?%$/.test(percentage.trim()) ? percentage.trim() : "0%";
}

/** How many results a list shows at first, and how many more it asks for at its end. */
const PAGE = 200;

/** How many results of `list` to show: the first page for another list, and as before on Back. */
function createLimit(name: string, list: () => string) {
  const [kept, setKept] = createKept(name, { list: "", limit: PAGE });
  const limit = createMemo(() => (kept().list === list() ? kept().limit : PAGE));
  return [limit, (limit: number) => setKept({ list: list(), limit })] as const;
}

export function LibraryScreen(props: {
  source: LibrarySource;
  /** Every channel of the Archive. */
  channels: { id: ChannelId; name: string }[];
  search: Search;
  onChange: (change: Partial<Search>) => void;
}) {
  const { hidden, deletion } = useContext(Videos);
  // One memo each, so another tab searches nothing again.
  const text = createMemo(() => props.search.query);
  const channel = createMemo(() => props.search.channel ?? null);
  const sort = createMemo(() => props.search.sort);
  const kind = createMemo(() => props.search.kind ?? null);
  const filter = createMemo(() => props.search.filter);
  const tag = createMemo(() => props.search.tag ?? null);

  const listed = () => JSON.stringify([text(), channel(), sort()]);
  const [limit, setLimit] = createLimit("results shown", () =>
    JSON.stringify([listed(), kind(), filter(), tag()]),
  );
  const [songLimit, setSongLimit] = createLimit("songs shown", listed);
  const [transcriptLimit, setTranscriptLimit] = createLimit("transcripts shown", listed);
  const scope = (limit: number) => ({ text: text(), channel: channel(), sort: sort(), limit });

  const results = createMemo(() => {
    hidden.revision();
    deletion.changed();
    return props.source.search({
      scope: scope(limit()),
      filter: filter(),
      kind: kind(),
      tag: tag(),
    });
  });
  const tags = createMemo(() => props.source.tags());
  const songs = createMemo(() => {
    hidden.revision();
    return props.source.songs(scope(songLimit()));
  });
  const transcripts = createMemo(() => {
    hidden.revision();
    return props.source.transcripts(scope(transcriptLimit()));
  });
  return (
    <Panel>
      <Page>
        <PageTitle>{text() ? `“${text()}” 검색 결과` : "검색"}</PageTitle>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="검색하지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          )}
        >
          <Loading
            fallback={
              <ResultsSkeleton tab={props.search.tab ?? "items"} onChange={props.onChange} />
            }
          >
            <SearchResults
              results={results()}
              songs={songs()}
              transcripts={transcripts()}
              search={props.search}
              onChange={props.onChange}
              channels={props.channels}
              tags={tags()}
              thumbnailUrl={(item) => props.source.thumbnailUrl(item)}
              onMore={(shown) => setLimit(shown + PAGE)}
              onMoreSongs={(shown) => setSongLimit(shown + PAGE)}
              onMoreTranscripts={(shown) => setTranscriptLimit(shown + PAGE)}
            />
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function tabChange(value: unknown): Partial<Search> {
  const tab = searchTabs.find((tab) => tab === value);
  return tab ? { tab } : {};
}

function ResultsSkeleton(props: { tab: SearchTab; onChange: (change: Partial<Search>) => void }) {
  return (
    <Tabs value={props.tab} onValueChange={(value) => props.onChange(tabChange(value))}>
      <div class={styles.tabs}>
        <LineTabs
          label="결과 종류"
          tabs={searchTabs.map((value) => ({ value, label: tabLabels[value], count: null }))}
        />
      </div>
      <Show when={props.tab !== "playlists"}>
        <ControlBarSkeleton>
          <ButtonPlace icon="chevronDown" size="lg">
            관련도순
          </ButtonPlace>
          <Show when={props.tab === "items"}>
            <ButtonPlace icon="filter" size="lg" />
            <ButtonPlace icon="tag" size="lg" />
          </Show>
        </ControlBarSkeleton>
      </Show>
      <Show
        when={props.tab === "posts"}
        fallback={
          <div class={styles.waiting}>
            <ResultRowsSkeleton label="항목 불러오는 중">
              {() => (
                <>
                  <div class={styles.channel}>
                    <AvatarPlace size="sm" />
                    <Bar width="88px" />
                  </div>
                  <div class={styles.meta}>
                    <Bar width="120px" />
                  </div>
                </>
              )}
            </ResultRowsSkeleton>
          </div>
        }
      >
        <div class={styles.waitingPosts}>
          <PostsSkeleton label="게시글 불러오는 중" />
        </div>
      </Show>
    </Tabs>
  );
}

function SearchResults(props: {
  results: LibraryResults;
  songs: SongResults;
  transcripts: TranscriptResults;
  search: Search;
  onChange: (change: Partial<Search>) => void;
  channels: { id: ChannelId; name: string }[];
  /** The person's own, on any item. */
  tags: string[];
  thumbnailUrl: (item: LibraryItem) => string | undefined;
  /** Each asks for more than the `shown` ones. */
  onMore: (shown: number) => void;
  onMoreSongs: (shown: number) => void;
  onMoreTranscripts: (shown: number) => void;
}) {
  const { hidden } = useContext(Videos);
  const query = () => props.search.query;
  const searched = () => query() !== "";
  const counts = (): Record<SearchTab, number> => ({
    items: props.results.counts[props.search.filter],
    posts: props.results.postCount,
    playlists: props.results.playlistCount,
    songs: props.songs.count,
    transcripts: props.transcripts.count,
  });
  const tab = () => props.search.tab ?? searchTabs.find((tab) => counts()[tab] > 0) ?? "items";
  const narrowed = () => {
    const { channel, kind, filter, tag } = props.search;
    if (channel !== undefined && tab() !== "playlists") return true;
    return tab() === "items" && (kind !== undefined || filter !== "all" || tag !== undefined);
  };
  /** Narrowing keeps the tab it was done on, even without results. */
  const narrow = (change: Partial<Search>) => props.onChange({ tab: tab(), ...change });
  const nothing = (kind: SearchTab) => (
    <Nothing
      tab={kind}
      searched={searched()}
      onClear={
        narrowed()
          ? () => narrow({ channel: undefined, kind: undefined, filter: "all", tag: undefined })
          : undefined
      }
    />
  );
  /** A tab has a bar once it can hold results. */
  const hasBar = createMemo(() => searched() || narrowed() || hidden.any() || counts()[tab()] > 0);
  /** What every bar takes. The bar outlives new results, which would otherwise close its menus. */
  const bar = (ref: (element: HTMLDivElement) => void, keepBar: KeepBar) => ({
    ref,
    onChange: (change: Partial<Search>) => keepBar(() => narrow(change)),
  });
  const context = () => searchContext(query(), props.results.items, props.thumbnailUrl);
  const play = (index?: number) =>
    listen(lineEntries(props.songs.lines, props.thumbnailUrl), index);
  let head: HTMLDivElement | undefined;
  // Other words start from the top.
  createEffect(query, (_, before) => {
    if (before !== undefined) head?.closest("main")?.scrollTo(0, 0);
  });
  return (
    <Tabs value={tab()} onValueChange={(value) => props.onChange(tabChange(value))}>
      <div class={styles.tabs} ref={(element) => (head = element)}>
        <LineTabs
          label="결과 종류"
          tabs={searchTabs.map((value) => ({
            value,
            label: tabLabels[value],
            count: counts()[value],
          }))}
        />
      </div>
      <TabsPanel value="items">
        <Results
          bar={(ref, keepBar) => (
            <Show when={hasBar()}>
              <SearchBar
                {...bar(ref, keepBar)}
                search={props.search}
                channels={props.channels}
                found={props.results.itemChannels}
                tags={props.tags}
              />
            </Show>
          )}
          shown={props.results.items.length}
          total={counts().items}
          onMore={props.onMore}
          nothing={nothing("items")}
        >
          <ul class={styles.rows}>
            <For each={props.results.items} keyed={(item) => item.id}>
              {(item, index) => (
                <ItemRow
                  item={item()}
                  line={props.results.lines[item().id]}
                  query={query()}
                  onWatch={() => follow(context, index())}
                  thumbnailUrl={props.thumbnailUrl}
                />
              )}
            </For>
          </ul>
        </Results>
      </TabsPanel>
      <TabsPanel value="posts">
        <Results
          bar={(ref, keepBar) => (
            <Show when={hasBar()}>
              <SearchBar
                {...bar(ref, keepBar)}
                search={props.search}
                channels={props.channels}
                found={props.results.postChannels}
              />
            </Show>
          )}
          shown={props.results.posts.length}
          total={counts().posts}
          onMore={props.onMore}
          nothing={nothing("posts")}
        >
          <ul class={styles.posts}>
            <For each={props.results.posts} keyed={(post) => post.id}>
              {(post) => <PostRow post={post()} query={query()} />}
            </For>
          </ul>
        </Results>
      </TabsPanel>
      <TabsPanel value="playlists">
        <Results
          shown={props.results.playlists.length}
          total={counts().playlists}
          onMore={props.onMore}
          nothing={nothing("playlists")}
        >
          <ul class={styles.rows}>
            <For each={props.results.playlists} keyed={(playlist) => playlist.id}>
              {(playlist) => (
                <PlaylistRow
                  playlist={playlist()}
                  query={query()}
                  thumbnailUrl={props.thumbnailUrl}
                />
              )}
            </For>
          </ul>
        </Results>
      </TabsPanel>
      <TabsPanel value="songs">
        <Results
          bar={(ref, keepBar) => (
            <Show when={searched()}>
              <SearchBar
                {...bar(ref, keepBar)}
                search={props.search}
                channels={props.channels}
                found={props.songs.channels}
                dated
                end={
                  <Show when={props.songs.lines.length > 0}>
                    <Button variant="float" size="lg" icon="play" onClick={() => play()}>
                      모두 재생
                    </Button>
                  </Show>
                }
              />
            </Show>
          )}
          shown={props.songs.lines.length}
          total={counts().songs}
          onMore={props.onMoreSongs}
          nothing={nothing("songs")}
        >
          <ul class={styles.rows}>
            <For each={props.songs.lines} keyed={false}>
              {(hit, index) => (
                <SongRow
                  hit={hit()}
                  query={query()}
                  thumbnailUrl={props.thumbnailUrl}
                  onListen={() => play(index)}
                />
              )}
            </For>
          </ul>
        </Results>
      </TabsPanel>
      <TabsPanel value="transcripts">
        <Results
          bar={(ref, keepBar) => (
            <Show when={searched()}>
              <SearchBar
                {...bar(ref, keepBar)}
                search={props.search}
                channels={props.channels}
                found={props.transcripts.channels}
                dated
              />
            </Show>
          )}
          shown={props.transcripts.hits.length}
          total={counts().transcripts}
          onMore={props.onMoreTranscripts}
          nothing={nothing("transcripts")}
        >
          <ul class={styles.rows}>
            <For each={props.transcripts.hits} keyed={false}>
              {(hit) => <TranscriptRow hit={hit()} thumbnailUrl={props.thumbnailUrl} />}
            </For>
          </ul>
        </Results>
      </TabsPanel>
    </Tabs>
  );
}

type KeepBar = (change: () => void) => void;

/** One tab's bar and list, which loads on as its end comes near. */
function Results(props: {
  bar?: (ref: (element: HTMLDivElement) => void, keepBar: KeepBar) => JSX.Element;
  shown: number;
  total: number;
  onMore: (shown: number) => void;
  nothing: JSX.Element;
  children: JSX.Element;
}) {
  let keepBar: KeepBar = (change) => change();
  return (
    <ListArea ref={(keep) => (keepBar = keep)}>
      {(ref) => (
        <>
          {props.bar?.(ref, (change) => keepBar(change))}
          <Show when={props.shown > 0} fallback={props.nothing}>
            {props.children}
          </Show>
          <Show when={props.shown < props.total}>
            <ListEnd shown={props.shown} onNear={() => props.onMore(props.shown)} />
          </Show>
        </>
      )}
    </ListArea>
  );
}

/** Tells when the end of a list of `shown` rows comes near the view, again after each growth. */
function ListEnd(props: { shown: number; onNear: () => void }) {
  let end: HTMLDivElement | undefined;
  createEffect(
    () => props.shown,
    () => {
      if (!end) return;
      const observer = new IntersectionObserver(
        (entries) => {
          // Several moves can arrive at once, the latest last.
          if (entries.at(-1)?.isIntersecting) props.onNear();
        },
        { root: end.closest("main"), rootMargin: "1200px" },
      );
      observer.observe(end);
      return () => observer.disconnect();
    },
  );
  return <div ref={(element) => (end = element)} />;
}

const tabLabels: Record<SearchTab, string> = {
  items: "영상",
  posts: "게시글",
  playlists: "재생목록",
  songs: "노래",
  transcripts: "스크립트",
};

/** What each tab shows before anything is searched or saved. */
const unsearched: Record<SearchTab, { icon: IconName; title: string; body: string }> = {
  items: {
    icon: "search",
    title: "아직 찾을 항목이 없어요",
    body: "채널을 등록하거나 파일을 가져오면 여기서 찾을 수 있어요.",
  },
  posts: {
    icon: "comment",
    title: "보존된 게시글이 없어요",
    body: "채널 다운로드 조건에서 게시글을 수집하면 여기서 찾을 수 있어요.",
  },
  playlists: {
    icon: "playlist",
    title: "팔로우한 재생목록이 없어요",
    body: "채널 다운로드 조건에서 재생목록을 고르면 여기서 찾을 수 있어요.",
  },
  songs: {
    icon: "music",
    title: "부른 노래를 찾아요",
    body: "세트리스트의 곡명이나 아티스트로 찾을 수 있어요.",
  },
  transcripts: {
    icon: "captions",
    title: "말한 내용을 찾아요",
    body: "스크립트와 자막에서 찾을 수 있어요.",
  },
};

function Nothing(props: { tab: SearchTab; searched: boolean; onClear?: () => void }) {
  return (
    <Show
      when={props.searched || props.onClear}
      fallback={
        <Empty icon={unsearched[props.tab].icon} title={unsearched[props.tab].title}>
          {unsearched[props.tab].body}
        </Empty>
      }
    >
      <Empty
        icon="search"
        title="찾은 결과가 없어요"
        action={
          <Show when={props.onClear}>
            {(clear) => <Button onClick={() => clear()()}>필터 지우기</Button>}
          </Show>
        }
      >
        {props.searched ? "다른 말로 찾거나 글자를 줄여 보세요." : "다른 조건을 골라 보세요."}
      </Empty>
    </Show>
  );
}

function ItemRow(props: {
  item: LibraryItem;
  /** The song line it was found by, when nothing else matched. */
  line: SungLine | undefined;
  query: string;
  /** Runs before the row opens Watch. */
  onWatch: () => void;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const play = () => libraryPlay(props.item);
  /** The song's time, where the video that the row opens has one. */
  const at = () => {
    const [line, found] = [props.line, play()];
    return line && (line.play === "online") === found?.online ? lineTime(line) : null;
  };
  const href = () => {
    const found = play();
    if (!found) return undefined;
    return at() === null ? playHref(found) : watchHref(props.item, props.line);
  };
  const videos = useContext(Videos);
  return (
    <ResultRow
      title={<Marked text={props.item.title} needle={props.query} />}
      href={href()}
      onFollow={props.onWatch}
      image={props.thumbnailUrl(props.item)}
      status={videoStatus(videos, props.item)}
      watched={watchedPart(props.item)}
      dim={videos.hidden.has(props.item.id)}
      badge={
        props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds)
      }
      menu={() => <VideoMenuItems video={libraryVideo(props.item)} />}
    >
      <p class={styles.channel}>
        <ChannelAvatar channel={props.item.channel} name={props.item.channelName} size="sm" />
        <span>
          <Marked text={props.item.channelName} needle={props.query} />
        </span>
      </p>
      <p class={styles.meta}>
        {props.item.source ? "YouTube" : "로컬 파일"} ·{" "}
        <PublishedDate published={props.item.published} /> <HiddenMark item={props.item.id} />{" "}
        <SavedMark saved={props.item.media === "saved"} />
      </p>
      <Show when={props.line}>
        {(line) => (
          <p class={styles.matched}>
            <Icon name="music" size={14} />
            <Show when={at() !== null}>
              <span class={styles.time}>{formatClock(at() ?? 0)}</span>
            </Show>
            <span>
              <Marked text={songText(line())} needle={props.query} />
            </span>
          </p>
        )}
      </Show>
    </ResultRow>
  );
}

function PostRow(props: { post: LibraryPost; query: string }) {
  const videoHref = () => {
    const video = props.post.video;
    return video?.item && video.playable ? `#play/${video.item}` : undefined;
  };
  return (
    <li class={styles.post}>
      <ChannelAvatar channel={props.post.channel} name={props.post.channelName} size="md" />
      <div class={styles.postBody}>
        <p class={styles.postHead}>
          <a class={styles.postAuthor} href={channelHref(props.post.channel, "posts")}>
            <Marked text={props.post.channelName} needle={props.query} />
          </a>
          <Show when={props.post.audience === "members"}>
            <span class={styles.postTag}>
              <Icon name="members" size={14} />
              회원 전용
            </span>
          </Show>
          <span class={styles.postDate}>
            <PublishedDate published={props.post.published} />
          </span>
          <Show when={props.post.edited}>
            <span class={styles.postTag}>
              <Icon name="history" size={13} />
              수정됨
            </span>
          </Show>
        </p>
        <Show when={props.post.body}>
          <p class={styles.postText}>
            <Marked text={props.post.body} needle={props.query} />
          </p>
        </Show>
        <Show when={props.post.imageCount > 0 || props.post.video}>
          <div class={styles.postFacts}>
            <Show when={props.post.imageCount > 0}>
              <span class={styles.postChip}>
                <Icon name="capture" size={14} />
                이미지 {props.post.imageCount}장
              </span>
            </Show>
            <Show when={props.post.video}>
              {(video) => (
                <Show
                  when={videoHref()}
                  fallback={
                    <span class={styles.postVideo}>
                      <Icon name="film" size={14} />
                      <span>
                        <Marked
                          text={video().title ?? video().video ?? "영상"}
                          needle={props.query}
                        />
                      </span>
                    </span>
                  }
                >
                  {(href) => (
                    <a class={styles.postVideo} href={href()}>
                      <Icon name="film" size={14} />
                      <span>
                        <Marked
                          text={video().title ?? video().video ?? "영상"}
                          needle={props.query}
                        />
                      </span>
                    </a>
                  )}
                </Show>
              )}
            </Show>
          </div>
        </Show>
        <Show when={props.post.poll}>
          {(poll) => (
            <>
              <ul class={styles.poll}>
                <For each={poll().choices} keyed={false}>
                  {(choice) => (
                    <li style={{ "--part": pollShare(choice().percentage) }}>
                      <span>
                        <Marked text={choice().text} needle={props.query} />
                      </span>
                      <Show when={choice().percentage}>{(share) => <span>{share()}</span>}</Show>
                    </li>
                  )}
                </For>
              </ul>
              <Show when={poll().total}>
                {(total) => <p class={styles.pollTotal}>{formatVotes(total())}</p>}
              </Show>
            </>
          )}
        </Show>
        <Show when={props.post.repost}>
          {(repost) => (
            <div class={styles.repost}>
              <Show when={repost().authorName}>
                {(author) => (
                  <p class={styles.repostAuthor}>
                    <Marked text={author()} needle={props.query} />
                  </p>
                )}
              </Show>
              <Show when={repost().body}>
                <p class={styles.repostText}>
                  <Marked text={repost().body} needle={props.query} />
                </p>
              </Show>
              <Show when={repost().imageCount > 0}>
                <div class={styles.postFacts}>
                  <span class={styles.postChip}>
                    <Icon name="capture" size={14} />
                    이미지 {repost().imageCount}장
                  </span>
                </div>
              </Show>
            </div>
          )}
        </Show>
      </div>
    </li>
  );
}

function PlaylistRow(props: {
  playlist: LibraryPlaylist;
  query: string;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const image = () => {
    const cover = props.playlist.coverItem;
    return cover ? props.thumbnailUrl(cover) : undefined;
  };
  const facts = () => {
    const parts = [`영상 ${props.playlist.entryCount}개`];
    if (props.playlist.unavailableCount > 0)
      parts.push(`볼 수 없음 ${props.playlist.unavailableCount}개`);
    if (props.playlist.removedCount > 0) parts.push(`빠짐 ${props.playlist.removedCount}개`);
    if (props.playlist.observed) parts.push(`확인 ${formatDay(props.playlist.observed)}`);
    return parts.join(" · ");
  };
  return (
    <ResultRow
      title={<Marked text={props.playlist.name} needle={props.query} />}
      href={`#playlist/${props.playlist.id}`}
      image={image()}
      badge={
        <>
          <Icon name="playlist" size={13} />
          {props.playlist.entryCount}개
        </>
      }
    >
      <Show when={props.playlist.publisherName}>
        {(name) => (
          <p class={styles.channel}>
            <ChannelAvatar channel={props.playlist.publisherChannel} name={name()} size="sm" />
            <span>
              <Marked text={name()} needle={props.query} />
            </span>
          </p>
        )}
      </Show>
      <p class={styles.meta}>{facts()}</p>
      <Show when={props.playlist.matchedEntry}>
        {(matched) => (
          <p class={styles.matched}>
            <Icon name="film" size={14} />
            <span>
              <Marked text={matched()} needle={props.query} />
            </span>
          </p>
        )}
      </Show>
    </ResultRow>
  );
}

/** `title - artist` of each song, joined by `separator`. */
function songText(hit: Pick<SungLine, "songs">, separator = " / ") {
  return hit.songs
    .map((song) => (song.artist ? `${song.title} - ${song.artist}` : song.title))
    .join(separator);
}

function SongRow(props: {
  hit: SongHit;
  query: string;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
  onListen: () => void;
}) {
  const item = () => props.hit.item;
  const videos = useContext(Videos);
  return (
    <ResultRow
      title={<Marked text={songText(props.hit)} needle={props.query} />}
      href={watchHref(item(), props.hit)}
      image={props.thumbnailUrl(item())}
      status={videoStatus(videos, item())}
      badge={timeBadge(props.hit)}
      menu={() => (
        <>
          <MenuItem icon="music" onSelect={props.onListen}>
            노래 모드로 재생
          </MenuItem>
          <MenuItem
            icon="copy"
            onSelect={() => {
              void navigator.clipboard.writeText(songText(props.hit, "\n"));
              toast.success("곡명을 복사했어요.");
            }}
          >
            곡명 복사
          </MenuItem>
          <SongPageItems songs={props.hit.songs} />
        </>
      )}
    >
      <LineSource item={item()} />
    </ResultRow>
  );
}

function TranscriptRow(props: {
  hit: TranscriptHit;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const item = () => props.hit.item;
  const videos = useContext(Videos);
  return (
    <ResultRow
      title={<Parts parts={props.hit.text} />}
      href={transcriptHref(props.hit)}
      image={props.thumbnailUrl(item())}
      status={videoStatus(videos, item())}
      badge={timeBadge(props.hit)}
    >
      <LineSource item={item()} />
    </ResultRow>
  );
}

/** Where Watch opens a hit, as a song line's, with `타임라인` on the hit's rows. */
function transcriptHref(hit: TranscriptHit) {
  const href = watchHref(hit.item, hit);
  return (
    href && `${href}/transcript/${encodeURIComponent(hit.source)}${hit.joined ? "/joined" : ""}`
  );
}

/** Where a line plays from, when it plays anywhere. */
function timeBadge(line: Parameters<typeof lineTime>[0]) {
  const at = lineTime(line);
  return at === null ? undefined : (
    <>
      <Icon name="play" size={13} />
      {formatClock(at)}
    </>
  );
}

/** The item, channel and date of a found line. */
function LineSource(props: { item: LibraryItem }) {
  return (
    <>
      <p class={styles.meta}>{props.item.title}</p>
      <p class={styles.channel}>
        <ChannelAvatar channel={props.item.channel} name={props.item.channelName} size="sm" />
        <span>{props.item.channelName}</span>
      </p>
      <p class={styles.meta}>
        <PublishedDate published={props.item.published} />{" "}
        <SavedMark saved={props.item.media === "saved"} />
      </p>
    </>
  );
}

/** Text whose matches the search marked. */
function Parts(props: { parts: TextPart[] }) {
  return (
    <For each={props.parts} keyed={false}>
      {(part) => (
        <Show when={part().marked} fallback={part().text}>
          <mark class={styles.match}>{part().text}</mark>
        </Show>
      )}
    </For>
  );
}

/** Marks the parts of a text that match any query word, without regard to case. */
function Marked(props: { text: string; needle: string }) {
  const parts = () => {
    const words = [...new Set(props.needle.trim().split(/\s+/).filter(Boolean))].slice(0, 8);
    if (words.length === 0) return [{ text: props.text, match: false }];
    const escaped = words
      .sort((a, b) => b.length - a.length)
      .map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
    return props.text
      .split(new RegExp(`(${escaped.join("|")})`, "gi"))
      .map((text, index) => ({ text, match: index % 2 === 1 }))
      .filter((part) => part.text.length > 0);
  };
  return (
    <For each={parts()} keyed={false}>
      {(part) => (
        <Show when={part().match} fallback={part().text}>
          <mark class={styles.match}>{part().text}</mark>
        </Show>
      )}
    </For>
  );
}
