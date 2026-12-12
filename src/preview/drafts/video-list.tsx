import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, flush, For, Match, Show, Switch } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import { Menu, MenuCheckbox, MenuGroup, MenuRadio, MenuSeparator } from "../../ui/components/menu";
import { formatClock } from "../../ui/format";
import { VideoCard } from "../../ui/layout/video-card";
import { VideoGrid, VideoGridSkeleton } from "../../ui/layout/video-grid";
import { formatDay, formatTime } from "./day";
import type { Video } from "./fixtures";
import { deleteFiles, download, findChannel, hide, statusOf } from "./library";
import { SaveToPlaylist } from "./new-playlist";
import { href } from "./route";
import styles from "./video-list.module.css";
import { VideoMenuItems } from "./video-menu";

const sorts = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
] as const;

type Sort = (typeof sorts)[number]["value"];

const order: Record<Sort, (a: Video, b: Video) => number> = {
  newest: (a, b) => b.publishedOn.localeCompare(a.publishedOn),
  oldest: (a, b) => a.publishedOn.localeCompare(b.publishedOn),
};

interface Filter {
  membersOnly: boolean;
  together: boolean;
  saved?: boolean;
  hidden: boolean;
}

const noFilter: Filter = { membersOnly: false, together: false, hidden: false };

/** One tab of a channel: the filter bar that floats over the grid, and the grid. */
export function VideoList(props: {
  channelId: string;
  videos: Video[];
  tags: string[];
  shape: "card" | "short";
}) {
  const [sort, setSort] = createSignal<Sort>("newest");
  const [filter, setFilter] = createSignal(noFilter);
  const [tags, setTags] = createSignal<string[]>([]);
  // `undefined` outside selection mode.
  const [selected, setSelected] = createSignal<ReadonlySet<string> | undefined>(undefined);

  let end: HTMLDivElement | undefined;

  /** Starts or ends selection mode. The pressed button goes away, so focus moves to its successor. */
  function switchMode(next: ReadonlySet<string> | undefined) {
    setSelected(next);
    flush();
    end?.querySelector("button")?.focus();
  }

  const change = (part: Partial<Filter>) => setFilter({ ...filter(), ...part });
  const filtered = () =>
    Object.values(filter()).some((value) => value === true) || filter().saved === false;
  function clear() {
    setFilter(noFilter);
    setTags([]);
  }

  const shown = createMemo(() => {
    const { membersOnly, together, saved, hidden } = filter();
    return props.videos
      .filter(
        (video) =>
          (hidden || !video.hidden) &&
          (!membersOnly || video.membersOnly) &&
          (!together || video.collaborators.length > 0) &&
          (saved === undefined || Boolean(video.savedOn) === saved) &&
          (tags().length === 0 || video.tags.some((tag) => tags().includes(tag))),
      )
      .sort(order[sort()]);
  });

  const Nothing = () => (
    <Switch
      fallback={
        <Empty
          icon="filter"
          title="맞는 영상이 없어요"
          action={<Button onClick={clear}>필터 지우기</Button>}
        >
          필터나 태그를 바꾸면 다른 영상이 보여요.
        </Empty>
      }
    >
      <Match when={props.videos.length === 0 && findChannel(props.channelId).status}>
        <VideoGridSkeleton label="첫 목록을 모으고 있어요" />
      </Match>
      <Match when={props.videos.length === 0}>
        <Empty icon="play" title="영상이 없어요">
          이 채널이 영상을 올리면 여기에 나타나요.
        </Empty>
      </Match>
    </Switch>
  );

  return (
    <>
      <div class={styles.bar}>
        <Menu
          trigger={(trigger) => (
            <Button {...trigger} variant="float" size="lg" trailingIcon="chevronDown">
              {sorts.find((option) => option.value === sort())?.label}
            </Button>
          )}
        >
          <MenuRadio value={sort()} options={[...sorts]} onChange={setSort} />
        </Menu>
        <Menu
          trigger={(trigger) => (
            <IconButton
              {...trigger}
              icon="filter"
              label="필터"
              variant="float"
              size="lg"
              active={filtered()}
            />
          )}
        >
          <MenuGroup label="필터" onReset={filtered() ? () => setFilter(noFilter) : undefined}>
            <MenuCheckbox
              label="회원 전용"
              checked={filter().membersOnly}
              onChange={(membersOnly) => change({ membersOnly })}
            />
            <MenuCheckbox
              label="콜라보"
              checked={filter().together}
              onChange={(together) => change({ together })}
            />
          </MenuGroup>
          <MenuSeparator />
          <MenuCheckbox
            label="다운로드"
            checked={filter().saved === true}
            onChange={(checked) => change({ saved: checked ? true : undefined })}
          />
          <MenuCheckbox
            label="미다운로드"
            checked={filter().saved === false}
            onChange={(checked) => change({ saved: checked ? false : undefined })}
          />
          <MenuSeparator />
          <MenuCheckbox
            label="숨긴 항목 보기"
            checked={filter().hidden}
            onChange={(hidden) => change({ hidden })}
          />
        </Menu>
        <Show when={props.tags.length > 0}>
          <TagMenu all={props.tags} chosen={tags()} onChange={setTags} />
        </Show>
        <div class={styles.end} ref={(element) => (end = element)}>
          <Show
            when={selected()}
            fallback={
              <IconButton
                icon="select"
                label="선택"
                variant="float"
                size="lg"
                onClick={() => switchMode(new Set())}
              />
            }
          >
            {(chosen) => (
              <SelectionBar
                chosen={chosen()}
                all={shown().map((video) => video.id)}
                onChange={setSelected}
                onEnd={() => switchMode(undefined)}
              />
            )}
          </Show>
        </div>
      </div>
      <div class={styles.list}>
        <Show when={shown().length > 0} fallback={<Nothing />}>
          <VideoGrid shape={props.shape}>
            <For each={shown()}>
              {(video) => (
                <ListedVideo
                  video={video}
                  channelId={props.channelId}
                  selected={selected()}
                  onSelect={setSelected}
                />
              )}
            </For>
          </VideoGrid>
        </Show>
      </div>
    </>
  );
}

export function TagMenu(props: {
  all: string[];
  chosen: string[];
  onChange: (chosen: string[]) => void;
}) {
  return (
    <Menu
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          icon="tag"
          label="태그"
          variant="float"
          size="lg"
          active={props.chosen.length > 0}
        />
      )}
    >
      <MenuGroup
        label="태그"
        onReset={props.chosen.length > 0 ? () => props.onChange([]) : undefined}
      >
        <For each={props.all}>
          {(tag) => (
            <MenuCheckbox
              label={tag}
              checked={props.chosen.includes(tag)}
              onChange={(checked) =>
                props.onChange(
                  checked ? [...props.chosen, tag] : props.chosen.filter((other) => other !== tag),
                )
              }
            />
          )}
        </For>
      </MenuGroup>
    </Menu>
  );
}

/** Replaces the select button while the list selects. Every finished action ends the mode. */
function SelectionBar(props: {
  chosen: ReadonlySet<string>;
  all: string[];
  onChange: (chosen: ReadonlySet<string>) => void;
  onEnd: () => void;
}) {
  const none = () => props.chosen.size === 0;

  function run(action: (ids: string[]) => void) {
    action([...props.chosen]);
    props.onEnd();
  }

  async function remove() {
    if (await deleteFiles([...props.chosen])) props.onEnd();
  }

  return (
    <div class={styles.selection} role="toolbar" aria-label="선택한 영상">
      <span class={styles.count}>{props.chosen.size}개 선택</span>
      <Button variant="ghost" size="sm" onClick={() => props.onChange(new Set(props.all))}>
        전체 선택
      </Button>
      <Button
        variant="ghost"
        size="sm"
        onClick={() => props.onChange(new Set(props.all.filter((id) => !props.chosen.has(id))))}
      >
        선택 반전
      </Button>
      <span class={styles.divider} />
      <IconButton
        icon="download"
        label="다운로드"
        size="sm"
        disabled={none()}
        onClick={() => run(download)}
      />
      <SaveToPlaylist
        videoIds={[...props.chosen]}
        trigger={(trigger) => (
          <IconButton
            {...trigger}
            icon="playlistAdd"
            label="재생목록에 저장"
            size="sm"
            disabled={none()}
          />
        )}
      />
      <IconButton
        icon="hide"
        label="목록에서 숨기기"
        size="sm"
        disabled={none()}
        onClick={() => run(hide)}
      />
      <span data-tone="danger" class={styles.delete}>
        <IconButton
          icon="trash"
          label="삭제"
          size="sm"
          disabled={none()}
          onClick={() => void remove()}
        />
      </span>
      <IconButton
        icon="close"
        label="선택 끝내기"
        variant="secondary"
        size="sm"
        onClick={() => props.onEnd()}
      />
    </div>
  );
}

function ListedVideo(props: {
  video: Video;
  channelId: string;
  selected: ReadonlySet<string> | undefined;
  onSelect: (selected: ReadonlySet<string>) => void;
}) {
  function toggle() {
    const next = new Set(props.selected);
    if (!next.delete(props.video.id)) next.add(props.video.id);
    props.onSelect(next);
  }

  return (
    <Card
      video={props.video}
      channel={props.video.channelId === props.channelId ? undefined : props.video.channelId}
      selection={
        props.selected && { selected: props.selected.has(props.video.id), onToggle: toggle }
      }
    />
  );
}

/** A video as a card, the same on every screen. */
export function Card(props: {
  video: Video;
  /** Id of the channel to name, where the screen does not say it. */
  channel?: string;
  /** Takes the place of the length, such as the time that is left. */
  badge?: JSX.Element;
  /** Leaves out the date where a heading already says it. */
  dateHidden?: boolean;
  /** Shows a Short like any other video. */
  wide?: boolean;
  selection?: { selected: boolean; onToggle: () => void };
}) {
  const short = () => props.video.kind === "short" && !props.wide;
  const status = () => statusOf(props.video);
  const badge = () => {
    if (props.badge) return props.badge;
    if (status() === "live") return <Recording />;
    if (status() === "scheduled") return "녹화 예약됨";
    return short() ? undefined : formatClock(props.video.durationSeconds);
  };

  return (
    <VideoCard
      title={props.video.title}
      href={href({ page: "watch", id: props.video.id })}
      image={props.video.thumbnail}
      shape={short() ? "short" : "card"}
      status={status()}
      badge={badge()}
      watched={props.video.watched}
      dim={props.video.hidden}
      selection={props.selection}
      meta={
        short() && !props.video.hidden ? undefined : (
          <>
            <Show when={props.channel}>
              {(id) => <span class={styles.channel}>{findChannel(id()).name}</span>}
            </Show>
            <Show when={!short() && !props.dateHidden}>
              <span>
                {props.video.broadcast?.state === "scheduled"
                  ? formatTime(props.video.broadcast.startsAt)
                  : formatDay(props.video.publishedOn)}
              </span>
            </Show>
            <Show when={props.video.membersOnly}>
              <span class={styles.fact}>
                <Icon name="members" size={14} />
                회원 전용
              </span>
            </Show>
            <Show when={props.video.hidden}>
              <span class={styles.fact}>
                <Icon name="hide" size={13} />
                숨김
              </span>
            </Show>
            <Show when={props.video.savedOn && !props.dateHidden}>
              <span class={styles.saved} role="img" aria-label="보존됨">
                <Icon name="download" size={14} />
              </span>
            </Show>
          </>
        )
      }
      menu={() => <VideoMenuItems video={props.video} />}
    />
  );
}

function Recording() {
  return (
    <>
      <span class={styles.dot} data-tone="live" />
      녹화 중
    </>
  );
}
