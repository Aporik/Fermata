import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, createSignal, For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { Avatar } from "../../ui/components/avatar";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { PageTitle } from "../../ui/components/heading";
import { Icon } from "../../ui/components/icon";
import { LineTabs } from "../../ui/components/line-tabs";
import { Menu, MenuCheckbox, MenuGroup, MenuRadio, MenuSeparator } from "../../ui/components/menu";
import { formatClock, formatDate } from "../../ui/format";
import { Page, Panel } from "../../ui/layout/panel";
import { ResultRow } from "../../ui/layout/result-row";
import { posts, type Video } from "./fixtures";
import { findChannel, library, registeredChannels, statusOf, takesPart } from "./library";
import { PostCard } from "./post-card";
import { href } from "./route";
import styles from "./search-page.module.css";
import { TagMenu } from "./video-list";
import { VideoMenuItems } from "./video-menu";
import { songs } from "./watch-fixtures";

const sorts = [
  { value: "relevance", label: "관련도순" },
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
] as const;

const kinds = { video: "영상", live: "라이브", short: "Shorts" };
type Kind = keyof typeof kinds;

const normalize = (text: string) => text.normalize("NFKC").toLowerCase();

/** Stays mounted for one query, so a new one starts without filters. */
export function SearchPage(props: { query: string }) {
  const [sort, setSort] = createSignal<(typeof sorts)[number]["value"]>("relevance");
  const [channel, setChannel] = createSignal("all");
  const [chosenKinds, setChosenKinds] = createSignal<Kind[]>([]);
  const [hidden, setHidden] = createSignal(false);
  const [tags, setTags] = createSignal<string[]>([]);

  const needle = () => normalize(props.query);
  const matches = (text: string) => normalize(text).includes(needle());

  /** The first line of the setlist that matches, when the title and the channel do not. */
  const line = (video: Video) =>
    video.kind === "live" && !matches(`${video.title} ${findChannel(video.channelId).name}`)
      ? songs.find((song) => matches(`${song.title} ${song.artist}`))
      : undefined;

  const found = createMemo(() => {
    const results = library.videos.filter(
      (video) =>
        (hidden() || !video.hidden) &&
        (channel() === "all" || takesPart(video, channel())) &&
        (chosenKinds().length === 0 || chosenKinds().includes(video.kind)) &&
        (tags().length === 0 || video.tags.some((tag) => tags().includes(tag))) &&
        (matches(`${video.title} ${findChannel(video.channelId).name}`) ||
          line(video) !== undefined),
    );
    const rank = (video: Video) => (matches(video.title) ? 0 : line(video) ? 2 : 1);
    return results.sort((a, b) => {
      const newest = b.publishedOn.localeCompare(a.publishedOn);
      if (sort() === "newest") return newest;
      if (sort() === "oldest") return -newest;
      return rank(a) - rank(b) || newest;
    });
  });
  const foundPosts = () =>
    posts.filter(
      (post) =>
        (channel() === "all" || post.channelId === channel()) &&
        matches(`${post.text} ${findChannel(post.channelId).name}`),
    );

  const channels = () => [
    { value: "all", label: "모든 채널" },
    ...registeredChannels().map(({ id, name }) => ({ value: id, label: name })),
  ];
  const limited = () => chosenKinds().length > 0 || hidden();
  const anyFilter = () => limited() || tags().length > 0 || channel() !== "all";
  function clear() {
    setChannel("all");
    setChosenKinds([]);
    setHidden(false);
    setTags([]);
  }

  const nothing = () => (
    <Empty
      icon="search"
      title="찾은 결과가 없어요"
      action={
        <Show when={anyFilter()}>
          <Button onClick={clear}>필터 지우기</Button>
        </Show>
      }
    >
      다른 말로 찾거나 글자를 줄여 보세요.
    </Empty>
  );
  const mark = (text: string) => <Marked text={text} needle={props.query} />;

  return (
    <Panel>
      <Page>
        <PageTitle>“{props.query}” 검색 결과</PageTitle>
        <Tabs defaultValue="videos">
          <div class={styles.tabs}>
            <LineTabs
              label="결과 종류"
              tabs={[
                { value: "videos", label: "영상", count: found().length },
                { value: "posts", label: "게시글", count: foundPosts().length },
              ]}
            />
          </div>
          <TabsPanel value="videos">
            <div class={styles.bar}>
              <Choice value={sort()} options={[...sorts]} onChange={setSort} />
              <Choice value={channel()} options={channels()} onChange={setChannel} />
              <Menu
                trigger={(trigger) => (
                  <IconButton
                    {...trigger}
                    icon="filter"
                    label="종류"
                    variant="float"
                    size="lg"
                    active={limited()}
                  />
                )}
              >
                <MenuGroup
                  label="종류"
                  onReset={
                    limited()
                      ? () => {
                          setChosenKinds([]);
                          setHidden(false);
                        }
                      : undefined
                  }
                >
                  <For each={Object.keys(kinds) as Kind[]}>
                    {(kind) => (
                      <MenuCheckbox
                        label={kinds[kind]}
                        checked={chosenKinds().includes(kind)}
                        onChange={(checked) =>
                          setChosenKinds(
                            checked
                              ? [...chosenKinds(), kind]
                              : chosenKinds().filter((other) => other !== kind),
                          )
                        }
                      />
                    )}
                  </For>
                </MenuGroup>
                <MenuSeparator />
                <MenuCheckbox label="숨긴 항목 보기" checked={hidden()} onChange={setHidden} />
              </Menu>
              <TagMenu
                all={[...new Set(library.videos.flatMap((video) => video.tags))]}
                chosen={tags()}
                onChange={setTags}
              />
            </div>
            <Show when={found().length > 0} fallback={nothing()}>
              <ul class={styles.rows}>
                <For each={found()}>
                  {(video) => (
                    <ResultRow
                      title={mark(video.title)}
                      href={href({ page: "watch", id: video.id, at: line(video)?.start })}
                      image={video.thumbnail}
                      status={statusOf(video)}
                      badge={
                        video.broadcast || video.kind === "short"
                          ? undefined
                          : formatClock(video.durationSeconds)
                      }
                      watched={video.watched}
                      dim={video.hidden}
                      menu={() => <VideoMenuItems video={video} />}
                    >
                      <p class={styles.channel}>
                        <Avatar
                          name={findChannel(video.channelId).name}
                          image={findChannel(video.channelId).image}
                          size="sm"
                        />
                        <span>{mark(findChannel(video.channelId).name)}</span>
                      </p>
                      <p class={styles.meta}>
                        {kinds[video.kind]} · {formatDate(video.publishedOn)}
                      </p>
                      <Show when={line(video)}>
                        {(song) => (
                          <p class={styles.song}>
                            <Icon name="music" size={14} />
                            <span>{formatClock(song().start)}</span>
                            <span>{mark(`${song().title} / ${song().artist}`)}</span>
                          </p>
                        )}
                      </Show>
                    </ResultRow>
                  )}
                </For>
              </ul>
            </Show>
          </TabsPanel>
          <TabsPanel value="posts">
            <div class={styles.bar}>
              <Choice value={channel()} options={channels()} onChange={setChannel} />
            </div>
            <Show when={foundPosts().length > 0} fallback={nothing()}>
              <ul class={styles.posts}>
                <For each={foundPosts()}>{(post) => <PostCard post={post} text={mark} />}</For>
              </ul>
            </Show>
          </TabsPanel>
        </Tabs>
      </Page>
    </Panel>
  );
}

function Choice<T extends string>(props: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <Menu
      trigger={(trigger) => (
        <Button {...trigger} variant="float" size="lg" trailingIcon="chevronDown">
          {props.options.find((option) => option.value === props.value)?.label}
        </Button>
      )}
    >
      <MenuRadio value={props.value} options={props.options} onChange={props.onChange} />
    </Menu>
  );
}

/** Marks the parts of a text that match, without regard to case. */
function Marked(props: { text: string; needle: string }): JSX.Element {
  const parts = () => {
    const escaped = props.needle.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return props.text
      .split(new RegExp(`(${escaped})`, "i"))
      .map((text, index) => ({ text, match: index % 2 === 1 }));
  };
  return (
    <For each={parts()}>
      {(part) => (part.match ? <mark class={styles.match}>{part.text}</mark> : part.text)}
    </For>
  );
}
