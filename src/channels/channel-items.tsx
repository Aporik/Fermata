import { createMemo, createSignal, Match, Show, Switch, useContext } from "solid-js";
import type { ChannelDetail, ChannelItemView, ItemId, Tab } from "../desktop/bindings";
import type { Downloads } from "../downloads/downloads";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import { fold } from "../organize/fold";
import { TagMenu } from "../organize/tag-menu";
import { builtInTags, distinct } from "../organize/tags";
import { channelContext } from "../player/playlist/entries";
import { follow } from "../player/playlist/playlist";
import { channelShorts } from "../shorts/channel-shorts";
import { openFeed } from "../shorts/feed";
import { Button, ButtonPlace, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ChoiceMenu, Menu, MenuCheckbox, MenuGroup, MenuSeparator } from "../ui/components/menu";
import { BAR_COVERS, ControlBarSkeleton, ListArea, ListBar } from "../ui/layout/list-bar";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import { VirtualGrid } from "../ui/layout/virtual-grid";
import { SelectionActions } from "../videos/selection-actions";
import { channelVideo, Videos } from "../videos/video-actions";
import styles from "./channel-items.module.css";
import { ItemCard } from "./item-card";
import { keepView, keptView, type ListView, type Sort } from "./list-view";
import type { ChannelsSource } from "./source";

const sorts: { value: Sort; label: string }[] = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
];

const unfiltered = {
  members: undefined,
  collaboration: undefined,
  saved: undefined,
  hidden: undefined,
};

/** One tab of a channel's items. */
export function ChannelItems(props: {
  channel: ChannelDetail;
  tab: Tab;
  source: ChannelsSource;
  downloads: Downloads;
  live: Live;
  /** The channel's first listing runs. */
  collecting: boolean;
  onRefresh: () => void;
}) {
  let keepBar = (change: () => void) => change();
  const { place: left, ...kept } = keptView();
  const address = location.hash;
  let place = left;
  const [view, setView] = createSignal<ListView>(kept);
  const [chosen, setChosen] = createSignal<ReadonlySet<string>>();

  const { hidden } = useContext(Videos);
  const inTab = createMemo(() => props.channel.items.filter((item) => item.tab === props.tab));
  const items = createMemo(() =>
    view().hidden ? inTab() : inTab().filter((item) => !hidden.has(item.id)),
  );
  const tagsOf = (item: ChannelItemView) => props.channel.tags[item.id] ?? [];
  /** The tags on the tab's items, built-in ones first. */
  const tags = createMemo(() => {
    const found = distinct(items().flatMap(tagsOf));
    const own = found.filter((tag) => !builtInTags.includes(tag));
    return [
      ...builtInTags.filter((tag) => found.includes(tag)),
      ...own.sort((a, b) => a.localeCompare(b)),
    ];
  });
  /** A tag that no item has any more narrows nothing. */
  const tag = createMemo(() => tags().find((candidate) => candidate === view().tag));
  const shown = createMemo(() => {
    const { sort, saved, members, collaboration } = view();
    const wanted = tag();
    const has = (other: string) => wanted !== undefined && fold(other) === fold(wanted);
    const found = items().filter(
      (item) =>
        (saved === undefined || item.hasMedia === saved) &&
        (!members || item.members) &&
        (!collaboration || item.collaboration) &&
        (wanted === undefined || tagsOf(item).some(has)),
    );
    return sort === "newest" ? found : found.toReversed();
  });
  const filtered = () =>
    view().saved !== undefined || !!view().members || !!view().collaboration || !!view().hidden;
  const shape = () => (props.tab === "shorts" ? "short" : "card");
  const thumbnailUrl = (item: ChannelItemView) => props.source.thumbnailUrl(item);
  const context = () =>
    channelContext(
      props.channel.name,
      shown(),
      (item) => isOpen(props.live.recording(item)),
      thumbnailUrl,
    );

  function change(change: Partial<ListView>) {
    const next = { ...view(), ...change };
    keepBar(() => {
      if (!("sort" in change) && chosen()) setChosen(new Set<string>());
      setView(next);
      place = undefined;
      keepView(next);
    });
  }

  function toggle(id: ItemId) {
    const next = new Set(chosen());
    if (!next.delete(id)) next.add(id);
    setChosen(next);
  }

  const Nothing = () => (
    <Switch
      fallback={
        <Empty
          icon="filter"
          title="맞는 영상이 없어요"
          action={
            <Button onClick={() => change({ ...unfiltered, tag: undefined })}>필터 지우기</Button>
          }
        >
          필터를 바꾸면 다른 영상이 보여요.
        </Empty>
      }
    >
      <Match when={!items().length && props.collecting}>
        <VideoGridSkeleton label="항목 수집 중" shape={shape()} />
      </Match>
      <Match when={!props.channel.items.length}>
        <Empty
          icon="film"
          title="아직 항목이 없어요"
          action={
            <Show when={props.channel.sources.length}>
              <Button icon="refresh" onClick={() => props.onRefresh()}>
                갱신
              </Button>
            </Show>
          }
        >
          {props.channel.sources.length
            ? "채널을 갱신해 새 항목을 확인해 보세요."
            : "파일을 가져오면 여기에 표시돼요."}
        </Empty>
      </Match>
      <Match when={!items().length && inTab().length}>
        <Empty
          icon="hide"
          title="모두 숨긴 영상이에요"
          action={<Button onClick={() => change({ hidden: true })}>숨긴 영상 보기</Button>}
        >
          필터에서 다시 볼 수 있어요.
        </Empty>
      </Match>
      <Match when={!items().length}>
        <Empty icon="play" title={nothing[props.tab]}>
          이 채널이 올리면 여기에 나타나요.
        </Empty>
      </Match>
    </Switch>
  );

  return (
    <ListArea ref={(keep) => (keepBar = keep)}>
      {(bar) => (
        <>
          <Show when={inTab().length}>
            <ListBar
              ref={bar}
              chosen={chosen()}
              all={shown().map((item) => item.id)}
              onChoose={setChosen}
              actions={(end) => (
                <SelectionActions
                  videos={shown()
                    .filter((item) => chosen()?.has(item.id))
                    .map(channelVideo)}
                  onDone={end}
                />
              )}
            >
              <ChoiceMenu
                value={view().sort}
                options={sorts}
                onChange={(sort) => change({ sort })}
              />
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
                <MenuGroup label="필터" onReset={filtered() ? () => change(unfiltered) : undefined}>
                  <MenuCheckbox
                    label="회원 전용"
                    checked={!!view().members}
                    onChange={(checked) => change({ members: checked || undefined })}
                  />
                  {/* YouTube does not name the other channels of Shorts. */}
                  <Show when={props.tab !== "shorts"}>
                    <MenuCheckbox
                      label="콜라보"
                      checked={!!view().collaboration}
                      onChange={(checked) => change({ collaboration: checked || undefined })}
                    />
                  </Show>
                  <MenuSeparator />
                  <MenuCheckbox
                    label="다운로드"
                    checked={view().saved === true}
                    onChange={(checked) => change({ saved: checked ? true : undefined })}
                  />
                  <MenuCheckbox
                    label="미다운로드"
                    checked={view().saved === false}
                    onChange={(checked) => change({ saved: checked ? false : undefined })}
                  />
                  <MenuSeparator />
                  <MenuCheckbox
                    label="숨긴 영상 보기"
                    checked={!!view().hidden}
                    onChange={(checked) => change({ hidden: checked || undefined })}
                  />
                </MenuGroup>
              </Menu>
              <Show when={props.tab !== "shorts" && tags().length}>
                <TagMenu floating tags={tags()} tag={tag()} onChange={(tag) => change({ tag })} />
              </Show>
            </ListBar>
          </Show>
          <div class={styles.list}>
            <Show when={shown().length} fallback={<Nothing />}>
              <VirtualGrid
                shape={shape()}
                items={shown()}
                key={(item) => item.id}
                covered={BAR_COVERS}
                place={place}
                onPlace={(now) => {
                  // A link may have opened another entry meanwhile.
                  if (location.hash !== address) return;
                  place = now;
                  keepView({ ...view(), place });
                }}
                chosen={chosen()}
                onChoose={setChosen}
              >
                {(item, index) => (
                  <ItemCard
                    item={item()}
                    shape={shape()}
                    downloads={props.downloads}
                    live={props.live}
                    thumbnailUrl={thumbnailUrl}
                    onWatch={() =>
                      props.tab === "shorts"
                        ? openFeed(channelShorts(shown(), thumbnailUrl))
                        : follow(context, index())
                    }
                    selection={
                      chosen() && {
                        selected: !!chosen()?.has(item().id),
                        onToggle: () => toggle(item().id),
                      }
                    }
                  />
                )}
              </VirtualGrid>
            </Show>
          </div>
        </>
      )}
    </ListArea>
  );
}

const nothing: Record<Tab, string> = {
  videos: "동영상이 없어요",
  live: "라이브가 없어요",
  shorts: "Shorts가 없어요",
};

/** Holds the place of `ChannelItems` while the channel is read. */
export function ChannelItemsSkeleton(props: { tab: Tab }) {
  return (
    <>
      <ControlBarSkeleton selects>
        <ButtonPlace icon="chevronDown" size="lg">
          최신순
        </ButtonPlace>
        <ButtonPlace icon="filter" size="lg" />
        <Show when={props.tab !== "shorts"}>
          <ButtonPlace icon="tag" size="lg" />
        </Show>
      </ControlBarSkeleton>
      <div class={styles.list}>
        <VideoGridSkeleton
          label="채널 불러오는 중"
          shape={props.tab === "shorts" ? "short" : "card"}
        />
      </div>
    </>
  );
}
