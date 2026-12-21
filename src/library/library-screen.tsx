import { SingingMenuItem } from "../downloads/singing";
import { TranscriptMenuItem } from "../downloads/transcripts";
import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { toast } from "@ui-sdk/solid/toast";
import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  onSettled,
  Show,
} from "solid-js";
import type {
  ItemId,
  LibraryFilter,
  LibraryItem,
  LibraryPlaylist,
  LibraryPost,
  LibraryResults,
  SongHit,
  SongResults,
  TextPart,
  TranscriptHit,
  TranscriptResults,
} from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import { lineEntries, listen } from "../listen/entries";
import { OrganizeMenuItems } from "../organize/menu-items";
import { TagMenu } from "../organize/tag-menu";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { libraryPlay, searchContext } from "../player/playlist/entries";
import { follow, playHref } from "../player/playlist/playlist";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SearchField } from "../ui/components/field";
import { PageTitle } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { LineTabs } from "../ui/components/line-tabs";
import { MenuItem } from "../ui/components/menu";
import { Segmented } from "../ui/components/segmented";
import { lineTime, watchHref } from "../songs/href";
import { SongPageItems } from "../songs/menu-items";
import { formatClock } from "../ui/format";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRow, ResultRowsSkeleton } from "../ui/layout/result-row";
import type { LibrarySource } from "./source";
import styles from "./library-screen.module.css";

type SearchTab = "items" | "posts" | "playlists" | "songs" | "transcripts";
const searchTabs: SearchTab[] = ["items", "posts", "playlists", "songs", "transcripts"];

const filters: { value: LibraryFilter; label: string }[] = [
  { value: "all", label: "전체" },
  { value: "saved", label: "보존됨" },
  { value: "metadataOnly", label: "메타데이터만" },
];
/** Typing waits this long before it searches. Enter searches at once. */
const pause = 150;

function formatDay(iso: string) {
  const date = new Date(iso);
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

function pollShare(percentage: string | null) {
  if (!percentage) return "0%";
  return /^\d+(?:\.\d+)?%$/.test(percentage.trim()) ? percentage.trim() : "0%";
}

export function LibraryScreen(props: {
  source: LibrarySource;
  /** Searches song lines for this text, as a setlist asks. */
  songs?: string;
}) {
  const [draft, setDraft] = createSignal("");
  const [text, setText] = createSignal("");
  const [tab, setTab] = createSignal<SearchTab>("items");
  const [filter, setFilter] = createSignal<LibraryFilter>("all");
  const [problem, setProblem] = createSignal<string>();
  const [tag, setTag] = createSignal<string>();
  const results = createMemo(() =>
    props.source.search({ text: text(), filter: filter(), tag: tag() ?? null }),
  );
  const tags = createMemo(() => props.source.tags());
  const songs = createMemo(() => props.source.songs(text()));
  const transcripts = createMemo(() => props.source.transcripts(text()));
  createEffect(
    () => props.songs,
    (asked) => {
      if (asked === undefined) return;
      setDraft(asked);
      setText(asked.trim());
      setTab("songs");
    },
  );
  let timer: number | undefined;
  function search(value: string, delay: number) {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => setText(value.trim()), delay);
  }
  onSettled(() => () => window.clearTimeout(timer));
  function run(task: Promise<void>) {
    setProblem(undefined);
    void task.catch((error) => setProblem(String(error)));
  }
  const open = (id: ItemId) => run(props.source.open(id));
  const reveal = (id: ItemId) => run(props.source.reveal(id));
  return (
    <Panel>
      <Page>
        <PageTitle>검색</PageTitle>
        <div class={styles.bar}>
          <div class={styles.field}>
            <SearchField
              label="영상, 게시글, 재생목록, 노래, 스크립트 찾기"
              value={draft()}
              onInput={(value) => {
                setDraft(value);
                search(value, pause);
              }}
              onSubmit={() => search(draft(), 0)}
            />
          </div>
        </div>
        <Show when={problem()}>
          {(message) => (
            <div class={styles.problem}>
              <Alert
                tone="danger"
                title="요청을 처리하지 못했어요"
                action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
              >
                {message()}
              </Alert>
            </div>
          )}
        </Show>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="검색하지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              {String(error())}
            </Alert>
          )}
        >
          <Loading
            fallback={
              <div class={styles.loading}>
                <ResultRowsSkeleton label="항목 불러오는 중" />
              </div>
            }
          >
            <SearchResults
              results={results()}
              songs={songs()}
              transcripts={transcripts()}
              tab={tab()}
              onTabChange={setTab}
              filter={filter()}
              onFilterChange={setFilter}
              tags={tags()}
              tag={tag()}
              onTagChange={setTag}
              query={text()}
              onOpen={open}
              onReveal={reveal}
              thumbnailUrl={(item) => props.source.thumbnailUrl(item)}
            />
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function SearchResults(props: {
  results: LibraryResults;
  songs: SongResults;
  transcripts: TranscriptResults;
  tab: SearchTab;
  onTabChange: (tab: SearchTab) => void;
  filter: LibraryFilter;
  onFilterChange: (filter: LibraryFilter) => void;
  /** The person's own, on any item. */
  tags: string[];
  tag: string | undefined;
  onTagChange: (tag: string | undefined) => void;
  query: string;
  onOpen: (id: ItemId) => void;
  onReveal: (id: ItemId) => void;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const searched = () => props.query !== "";
  const itemTotal = () => props.results.counts[props.filter];
  return (
    <Tabs
      value={props.tab}
      onValueChange={(next) => {
        const found = searchTabs.find((value) => value === next);
        if (found) props.onTabChange(found);
      }}
    >
      <div class={styles.tabs}>
        <LineTabs
          label="결과 종류"
          tabs={[
            { value: "items", label: "영상", count: itemTotal() },
            { value: "posts", label: "게시글", count: props.results.postCount },
            { value: "playlists", label: "재생목록", count: props.results.playlistCount },
            { value: "songs", label: "노래", count: props.songs.count },
            { value: "transcripts", label: "스크립트", count: props.transcripts.count },
          ]}
        />
      </div>
      <TabsPanel value="items">
        <div class={styles.filters}>
          <Segmented
            label="보존 상태"
            value={props.filter}
            options={filters}
            onChange={props.onFilterChange}
          />
          <TagMenu own={props.tags} tag={props.tag} onChange={props.onTagChange} />
        </div>
        <ItemResults
          results={props.results}
          filter={props.filter}
          tag={props.tag}
          query={props.query}
          searched={searched()}
          onShowAll={() => {
            props.onFilterChange("all");
            props.onTagChange(undefined);
          }}
          onOpen={props.onOpen}
          onReveal={props.onReveal}
          thumbnailUrl={props.thumbnailUrl}
        />
      </TabsPanel>
      <TabsPanel value="posts">
        <PostResults
          posts={props.results.posts}
          total={props.results.postCount}
          query={props.query}
          searched={searched()}
        />
      </TabsPanel>
      <TabsPanel value="playlists">
        <PlaylistResults
          playlists={props.results.playlists}
          total={props.results.playlistCount}
          query={props.query}
          searched={searched()}
        />
      </TabsPanel>
      <TabsPanel value="songs">
        <SongResultList
          songs={props.songs}
          query={props.query}
          searched={searched()}
          thumbnailUrl={props.thumbnailUrl}
        />
      </TabsPanel>
      <TabsPanel value="transcripts">
        <TranscriptResultList
          transcripts={props.transcripts}
          searched={searched()}
          thumbnailUrl={props.thumbnailUrl}
        />
      </TabsPanel>
    </Tabs>
  );
}

function ItemResults(props: {
  results: LibraryResults;
  filter: LibraryFilter;
  tag: string | undefined;
  query: string;
  searched: boolean;
  onShowAll: () => void;
  onOpen: (id: ItemId) => void;
  onReveal: (id: ItemId) => void;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const total = () => props.results.counts[props.filter];
  const tagged = () => props.tag !== undefined;
  const empty = () => !props.searched && !tagged() && props.results.counts.all === 0;
  const context = () => searchContext(props.query, props.results.items, props.thumbnailUrl);
  return (
    <Show
      when={props.results.items.length > 0}
      fallback={
        <Show
          when={!empty()}
          fallback={
            <Empty icon="search" title="아직 찾을 항목이 없어요">
              채널을 등록하거나 파일을 가져오면 여기서 찾을 수 있어요.
            </Empty>
          }
        >
          <Empty
            icon="search"
            title="찾은 결과가 없어요"
            action={
              <Show when={tagged() || (props.filter !== "all" && props.results.counts.all > 0)}>
                <Button onClick={() => props.onShowAll()}>전체 보기</Button>
              </Show>
            }
          >
            {props.searched ? "다른 말로 찾거나 글자를 줄여 보세요." : "다른 조건을 골라 보세요."}
          </Empty>
        </Show>
      }
    >
      <p class={styles.summary}>
        항목 {total()}개
        <Show when={total() > props.results.items.length}>
          {" "}
          · 앞의 {props.results.items.length}개만 보여요. 검색어를 더 입력해 보세요.
        </Show>
      </p>
      <ul class={styles.rows}>
        <For each={props.results.items} keyed={(item) => item.id}>
          {(item, index) => (
            <ItemRow
              item={item()}
              query={props.query}
              onWatch={() => follow(context, index())}
              onOpen={props.onOpen}
              onReveal={props.onReveal}
              thumbnailUrl={props.thumbnailUrl}
            />
          )}
        </For>
      </ul>
    </Show>
  );
}

function ItemRow(props: {
  item: LibraryItem;
  query: string;
  /** Runs before the row opens Watch. */
  onWatch: () => void;
  onOpen: (id: ItemId) => void;
  onReveal: (id: ItemId) => void;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const playable = () => props.item.media === "saved";
  const play = () => libraryPlay(props.item);
  const online = () => play()?.online === true;
  const href = () => {
    const found = play();
    return found ? playHref(found) : undefined;
  };
  const status = () => (props.item.media === "metadataOnly" ? undefined : props.item.media);
  const menu = () => (
    <>
      <Show when={playable()}>
        <MultiviewMenuItem item={props.item.id} title={props.item.title} />
      </Show>
      <OrganizeMenuItems item={props.item.id} />
      <Show when={props.item.media !== "metadataOnly" || props.item.source?.provider === "youtube"}>
        <SingingMenuItem item={props.item.id} title={props.item.title} />
      </Show>
      <Show when={playable()}>
        <TranscriptMenuItem item={props.item.id} />
      </Show>
      <Show when={playable()}>
        <MenuItem icon="play" onSelect={() => props.onOpen(props.item.id)}>
          기본 플레이어로 열기
        </MenuItem>
      </Show>
      <Show when={online()}>
        <MenuItem
          icon="play"
          onSelect={() => {
            props.onWatch();
            location.hash = `play/${props.item.id}/online`;
          }}
        >
          온라인으로 재생
        </MenuItem>
      </Show>
      <MenuItem icon="folder" onSelect={() => props.onReveal(props.item.id)}>
        폴더 열기
      </MenuItem>
    </>
  );
  return (
    <ResultRow
      title={<Marked text={props.item.title} needle={props.query} />}
      href={href()}
      onFollow={props.onWatch}
      image={props.thumbnailUrl(props.item)}
      status={status()}
      badge={
        props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds)
      }
      menu={menu}
    >
      <p class={styles.channel}>
        <Avatar name={props.item.channelName} size="sm" />
        <span>
          <Marked text={props.item.channelName} needle={props.query} />
        </span>
      </p>
      <p class={styles.meta}>
        {props.item.source ? "YouTube" : "로컬 파일"} ·{" "}
        {formatPublished(props.item.published).label}
      </p>
    </ResultRow>
  );
}

function PostResults(props: {
  posts: LibraryPost[];
  total: number;
  query: string;
  searched: boolean;
}) {
  const empty = () => !props.searched && props.total === 0;
  return (
    <Show
      when={props.posts.length > 0}
      fallback={
        <Show
          when={!empty()}
          fallback={
            <Empty icon="comment" title="보존된 게시글이 없어요">
              채널 다운로드 조건에서 게시글을 수집하면 여기서 찾을 수 있어요.
            </Empty>
          }
        >
          <Empty icon="search" title="찾은 게시글이 없어요">
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        </Show>
      }
    >
      <p class={styles.summary}>
        게시글 {props.total}개
        <Show when={props.total > props.posts.length}>
          {" "}
          · 앞의 {props.posts.length}개만 보여요. 검색어를 더 입력해 보세요.
        </Show>
      </p>
      <ul class={styles.posts}>
        <For each={props.posts} keyed={(post) => post.id}>
          {(post) => <PostRow post={post()} query={props.query} />}
        </For>
      </ul>
    </Show>
  );
}

function PostRow(props: { post: LibraryPost; query: string }) {
  const videoHref = () => {
    const video = props.post.video;
    return video?.item && video.playable ? `#play/${video.item}` : undefined;
  };
  return (
    <li class={styles.post}>
      <Avatar name={props.post.channelName} size="md" />
      <div class={styles.postBody}>
        <p class={styles.postHead}>
          <a class={styles.postAuthor} href={`#channel/${props.post.channel}`}>
            <Marked text={props.post.channelName} needle={props.query} />
          </a>
          <Show when={props.post.audience === "members"}>
            <span class={styles.postTag}>
              <Icon name="members" size={14} />
              회원 전용
            </span>
          </Show>
          <span class={styles.postDate}>{formatPublished(props.post.published).label}</span>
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
                {(total) => <p class={styles.pollTotal}>{total()}</p>}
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

function PlaylistResults(props: {
  playlists: LibraryPlaylist[];
  total: number;
  query: string;
  searched: boolean;
}) {
  const empty = () => !props.searched && props.total === 0;
  return (
    <Show
      when={props.playlists.length > 0}
      fallback={
        <Show
          when={!empty()}
          fallback={
            <Empty icon="playlist" title="팔로우한 재생목록이 없어요">
              채널 다운로드 조건에서 재생목록을 고르면 여기서 찾을 수 있어요.
            </Empty>
          }
        >
          <Empty icon="search" title="찾은 재생목록이 없어요">
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        </Show>
      }
    >
      <p class={styles.summary}>
        재생목록 {props.total}개
        <Show when={props.total > props.playlists.length}>
          {" "}
          · 앞의 {props.playlists.length}개만 보여요. 검색어를 더 입력해 보세요.
        </Show>
      </p>
      <ul class={styles.rows}>
        <For each={props.playlists} keyed={(playlist) => playlist.id}>
          {(playlist) => <PlaylistRow playlist={playlist()} query={props.query} />}
        </For>
      </ul>
    </Show>
  );
}

function PlaylistRow(props: { playlist: LibraryPlaylist; query: string }) {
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
            <Avatar name={name()} size="sm" />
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

function SongResultList(props: {
  songs: SongResults;
  query: string;
  searched: boolean;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  return (
    <Show
      when={props.songs.lines.length > 0}
      fallback={
        <Show
          when={props.searched}
          fallback={
            <Empty icon="music" title="부른 노래를 찾아요">
              세트리스트의 곡명이나 아티스트로 찾을 수 있어요.
            </Empty>
          }
        >
          <Empty icon="search" title="찾은 노래가 없어요">
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        </Show>
      }
    >
      <div class={styles.songsHeader}>
        <p class={styles.summary}>
          노래 {props.songs.count}개
          <Show when={props.songs.count > props.songs.lines.length}>
            {" "}
            · 앞의 {props.songs.lines.length}개만 보여요. 검색어를 더 입력해 보세요.
          </Show>
        </p>
        <Button
          size="sm"
          icon="play"
          onClick={() => listen(lineEntries(props.songs.lines, props.thumbnailUrl))}
        >
          모두 재생
        </Button>
      </div>
      <ul class={styles.rows}>
        <For each={props.songs.lines}>
          {(hit, index) => (
            <SongRow
              hit={hit}
              query={props.query}
              thumbnailUrl={props.thumbnailUrl}
              onListen={() => listen(lineEntries(props.songs.lines, props.thumbnailUrl), index())}
            />
          )}
        </For>
      </ul>
    </Show>
  );
}

/** `title - artist` of each song, joined by `separator`. */
function songText(hit: SongHit, separator = " / ") {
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
  return (
    <ResultRow
      title={<Marked text={songText(props.hit)} needle={props.query} />}
      href={watchHref(item(), props.hit)}
      image={props.thumbnailUrl(item())}
      status={savedStatus(item())}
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

function TranscriptResultList(props: {
  transcripts: TranscriptResults;
  searched: boolean;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  return (
    <Show
      when={props.transcripts.hits.length > 0}
      fallback={
        <Show
          when={props.searched}
          fallback={
            <Empty icon="captions" title="말한 내용을 찾아요">
              스크립트와 자막에서 찾을 수 있어요.
            </Empty>
          }
        >
          <Empty icon="search" title="찾은 스크립트가 없어요">
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        </Show>
      }
    >
      <p class={styles.summary}>
        스크립트 {props.transcripts.count}개
        <Show when={props.transcripts.count > props.transcripts.hits.length}>
          {" "}
          · 앞의 {props.transcripts.hits.length}개만 보여요. 검색어를 더 입력해 보세요.
        </Show>
      </p>
      <ul class={styles.rows}>
        <For each={props.transcripts.hits}>
          {(hit) => <TranscriptRow hit={hit} thumbnailUrl={props.thumbnailUrl} />}
        </For>
      </ul>
    </Show>
  );
}

function TranscriptRow(props: {
  hit: TranscriptHit;
  thumbnailUrl: (item: LibraryItem) => string | undefined;
}) {
  const item = () => props.hit.item;
  return (
    <ResultRow
      title={<Parts parts={props.hit.text} />}
      href={transcriptHref(props.hit)}
      image={props.thumbnailUrl(item())}
      status={savedStatus(item())}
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

/** The saved state a thumbnail shows, which metadata-only items lack. */
function savedStatus(item: LibraryItem) {
  return item.media === "metadataOnly" ? undefined : item.media;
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
        <Avatar name={props.item.channelName} size="sm" />
        <span>{props.item.channelName}</span>
      </p>
      <p class={styles.meta}>{formatPublished(props.item.published).label}</p>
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
