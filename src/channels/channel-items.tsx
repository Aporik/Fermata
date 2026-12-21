import { createMemo, createSignal, Match, Show, Switch } from "solid-js";
import type { ChannelDetail, ChannelItemView, ItemId, QualityDto, Tab } from "../desktop/bindings";
import type { Downloads } from "../downloads/downloads";
import { QualityItems } from "../downloads/save-menu";
import { itemStep } from "../downloads/step";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import { SaveToCollection } from "../organize/new-collection";
import { fold } from "../organize/fold";
import { useOrganizer } from "../organize/organizer";
import { TagMenu } from "../organize/tag-menu";
import { builtInTags, distinct } from "../organize/tags";
import { channelContext } from "../player/playlist/entries";
import { follow } from "../player/playlist/playlist";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Menu, MenuCheckbox, MenuGroup, MenuRadio } from "../ui/components/menu";
import { BAR_COVERS, ListArea, ListBar } from "../ui/layout/list-bar";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import { VirtualGrid } from "../ui/layout/virtual-grid";
import styles from "./channel-items.module.css";
import { ItemCard } from "./item-card";
import { keepView, keptView, type ListView, type Sort } from "./list-view";
import type { ChannelsSource } from "./source";

const sorts: { value: Sort; label: string }[] = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
];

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

  const items = createMemo(() => props.channel.items.filter((item) => item.tab === props.tab));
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
    const { sort, saved } = view();
    const wanted = tag();
    const has = (other: string) => wanted !== undefined && fold(other) === fold(wanted);
    const found = items().filter(
      (item) =>
        (saved === undefined || item.hasMedia === saved) &&
        (wanted === undefined || tagsOf(item).some(has)),
    );
    return sort === "newest" ? found : found.toReversed();
  });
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
      if (("saved" in change || "tag" in change) && chosen()) setChosen(new Set<string>());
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
            <Button onClick={() => change({ saved: undefined, tag: undefined })}>
              필터 지우기
            </Button>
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
          <Show when={items().length}>
            <ListBar
              ref={bar}
              chosen={chosen()}
              all={shown().map((item) => item.id)}
              onChoose={setChosen}
              actions={(end) => (
                <SelectionActions
                  items={shown().filter((item) => chosen()?.has(item.id))}
                  downloads={props.downloads}
                  live={props.live}
                  onDone={end}
                />
              )}
            >
              <Menu
                trigger={(trigger) => (
                  <Button {...trigger} variant="float" size="lg" trailingIcon="chevronDown">
                    {sorts.find((option) => option.value === view().sort)?.label}
                  </Button>
                )}
              >
                <MenuRadio
                  value={view().sort}
                  options={sorts}
                  onChange={(sort) => change({ sort })}
                />
              </Menu>
              <Menu
                trigger={(trigger) => (
                  <IconButton
                    {...trigger}
                    icon="filter"
                    label="필터"
                    variant="float"
                    size="lg"
                    active={view().saved !== undefined}
                  />
                )}
              >
                <MenuGroup
                  label="필터"
                  onReset={
                    view().saved === undefined ? undefined : () => change({ saved: undefined })
                  }
                >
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
                    onWatch={() => follow(context, index())}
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

/** What selection mode does with `items`. */
function SelectionActions(props: {
  items: ChannelItemView[];
  downloads: Downloads;
  live: Live;
  onDone: () => void;
}) {
  const organizer = useOrganizer();
  /** The ones that a save would fetch: on YouTube, not saved, over, and without a job under way. */
  const unsaved = createMemo(() =>
    props.items.filter((item) => {
      if (item.source?.provider !== "youtube" || item.hasMedia || item.airing) return false;
      const step = itemStep(props.downloads, props.live, item.id);
      return !step || step.status === "failed";
    }),
  );
  function save(quality: QualityDto) {
    for (const item of unsaved()) props.downloads.save(item.id, quality);
    props.onDone();
  }
  return (
    <>
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton
            {...trigger}
            icon="download"
            label="다운로드"
            size="sm"
            disabled={!unsaved().length}
          />
        )}
      >
        <QualityItems onSave={save} />
      </Menu>
      <Show when={organizer}>
        {(organizer) => (
          <SaveToCollection
            organizer={organizer()}
            items={props.items.map((item) => item.id)}
            onSaved={props.onDone}
            trigger={(trigger) => (
              <IconButton
                {...trigger}
                icon="playlistAdd"
                label="재생목록에 저장"
                size="sm"
                disabled={!props.items.length}
              />
            )}
          />
        )}
      </Show>
    </>
  );
}
