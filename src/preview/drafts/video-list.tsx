import { createMemo, createSignal, flush, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import {
  Menu,
  MenuCheckbox,
  MenuGroup,
  MenuItem,
  MenuRadio,
  MenuSeparator,
} from "../../ui/components/menu";
import { formatClock } from "../../ui/format";
import { VideoCard } from "../../ui/layout/video-card";
import { VideoGrid } from "../../ui/layout/video-grid";
import { formatDay } from "./day";
import { findChannel, type Video } from "./fixtures";
import { later } from "./later";
import { href } from "./route";
import styles from "./video-list.module.css";
import { askToDelete, PlaylistItems, VideoMenuItems } from "./video-menu";

const sorts = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
  { value: "title", label: "제목순" },
] as const;

type Sort = (typeof sorts)[number]["value"];

const order: Record<Sort, (a: Video, b: Video) => number> = {
  newest: (a, b) => b.publishedOn.localeCompare(a.publishedOn),
  oldest: (a, b) => a.publishedOn.localeCompare(b.publishedOn),
  title: (a, b) => a.title.localeCompare(b.title, "ko"),
};

interface Filter {
  membersOnly: boolean;
  together: boolean;
  saved?: boolean;
  hidden: boolean;
}

const noFilter: Filter = { membersOnly: false, together: false, hidden: false };

/** One tab of a channel: the filter bar that floats over the grid, and the grid. */
export function VideoList(props: { videos: Video[]; shape: "card" | "short" }) {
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

  const shown = createMemo(() => {
    const { membersOnly, together, saved, hidden } = filter();
    return props.videos
      .filter(
        (video) =>
          video.hidden === hidden &&
          (!membersOnly || video.membersOnly) &&
          (!together || video.collaborators.length > 0) &&
          (saved === undefined || video.saved === saved) &&
          (tags().length === 0 || video.tags.some((tag) => tags().includes(tag))),
      )
      .sort(order[sort()]);
  });
  const allTags = createMemo(() => [...new Set(props.videos.flatMap((video) => video.tags))]);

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
          <MenuGroup label="필터">
            <MenuCheckbox
              label="회원 전용"
              checked={filter().membersOnly}
              onChange={(membersOnly) => change({ membersOnly })}
            />
            <MenuCheckbox
              label="함께한 영상"
              checked={filter().together}
              onChange={(together) => change({ together })}
            />
          </MenuGroup>
          <MenuSeparator />
          <MenuCheckbox
            label="다운로드함"
            checked={filter().saved === true}
            onChange={(checked) => change({ saved: checked ? true : undefined })}
          />
          <MenuCheckbox
            label="다운로드 안 함"
            checked={filter().saved === false}
            onChange={(checked) => change({ saved: checked ? false : undefined })}
          />
          <MenuSeparator />
          <MenuCheckbox
            label="숨긴 영상 보기"
            checked={filter().hidden}
            onChange={(hidden) => change({ hidden })}
          />
          <Show when={filtered()}>
            <MenuSeparator />
            <MenuItem icon="reset" onSelect={() => setFilter(noFilter)}>
              필터 지우기
            </MenuItem>
          </Show>
        </Menu>
        <Show when={allTags().length > 0}>
          <Menu
            trigger={(trigger) => (
              <IconButton
                {...trigger}
                icon="tag"
                label="태그"
                variant="float"
                size="lg"
                active={tags().length > 0}
              />
            )}
          >
            <MenuGroup label="태그">
              <For each={allTags()}>
                {(tag) => (
                  <MenuCheckbox
                    label={tag}
                    checked={tags().includes(tag)}
                    onChange={(checked) =>
                      setTags(checked ? [...tags(), tag] : tags().filter((other) => other !== tag))
                    }
                  />
                )}
              </For>
            </MenuGroup>
          </Menu>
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
        <Show
          when={shown().length > 0}
          fallback={
            <Empty
              icon="filter"
              title="맞는 영상이 없어요"
              action={
                <Button
                  onClick={() => {
                    setFilter(noFilter);
                    setTags([]);
                  }}
                >
                  필터 지우기
                </Button>
              }
            >
              필터나 태그를 바꾸면 다른 영상이 보여요.
            </Empty>
          }
        >
          <VideoGrid shape={props.shape}>
            <For each={shown()}>
              {(video) => (
                <Card
                  video={video}
                  short={props.shape === "short"}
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

/** Replaces the select button while the list selects. Every finished action ends the mode. */
function SelectionBar(props: {
  chosen: ReadonlySet<string>;
  all: string[];
  onChange: (chosen: ReadonlySet<string>) => void;
  onEnd: () => void;
}) {
  const none = () => props.chosen.size === 0;

  function run() {
    later();
    props.onEnd();
  }

  async function remove() {
    if (await askToDelete(props.chosen.size)) props.onEnd();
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
      <IconButton icon="download" label="다운로드" size="sm" disabled={none()} onClick={run} />
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton
            {...trigger}
            icon="playlistAdd"
            label="재생목록에 저장"
            size="sm"
            disabled={none()}
          />
        )}
      >
        <PlaylistItems onDone={() => props.onEnd()} />
      </Menu>
      <IconButton icon="hide" label="목록에서 숨기기" size="sm" disabled={none()} onClick={run} />
      <IconButton
        icon="trash"
        label="삭제"
        size="sm"
        disabled={none()}
        onClick={() => void remove()}
      />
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

function Card(props: {
  video: Video;
  short: boolean;
  selected: ReadonlySet<string> | undefined;
  onSelect: (selected: ReadonlySet<string>) => void;
}) {
  function toggle() {
    const next = new Set(props.selected);
    if (!next.delete(props.video.id)) next.add(props.video.id);
    props.onSelect(next);
  }

  return (
    <VideoCard
      title={props.video.title}
      href={href({ page: "watch", id: props.video.id })}
      image={props.video.thumbnail}
      shape={props.short ? "short" : "card"}
      status={props.video.status}
      badge={props.short ? undefined : formatClock(props.video.durationSeconds)}
      watched={props.video.watched}
      selection={
        props.selected && { selected: props.selected.has(props.video.id), onToggle: toggle }
      }
      meta={props.short ? undefined : <Meta video={props.video} />}
      menu={
        props.short ? undefined : (
          <Menu
            align="end"
            trigger={(trigger) => (
              <IconButton {...trigger} icon="moreVertical" label="영상 메뉴" shape="tall" />
            )}
          >
            <VideoMenuItems video={props.video} />
          </Menu>
        )
      }
    />
  );
}

function Meta(props: { video: Video }) {
  return (
    <>
      <Show when={props.video.collaborators[0]}>
        {(id) => (
          <>
            {findChannel(id()).name}
            <span>·</span>
          </>
        )}
      </Show>
      {formatDay(props.video.publishedOn)}
      <Show when={props.video.membersOnly}>
        <span>·</span>
        <Icon name="members" size={14} />
        회원 전용
      </Show>
      <Show when={props.video.saved}>
        <span class={styles.saved} role="img" aria-label="보존됨">
          <Icon name="download" size={14} />
        </span>
      </Show>
    </>
  );
}
