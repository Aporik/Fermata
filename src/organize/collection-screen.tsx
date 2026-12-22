import { createEffect, createMemo, createSignal, For, Show, useContext } from "solid-js";
import type { CollectionDto, CollectionId, ItemId, LibraryItem } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { DragHandle } from "../ui/components/sortable-list";
import { Empty } from "../ui/components/empty";
import { Menu, MenuItem, MenuRadio } from "../ui/components/menu";
import { ListBar } from "../ui/layout/list-bar";
import { ListPage, ListPageSkeleton } from "../ui/layout/list-page";
import { Page, Panel } from "../ui/layout/panel";
import { createRowSelection, SelectableList } from "../ui/layout/row-selection";
import { VideoRow, VideoRowsSkeleton } from "../ui/layout/video-row";
import { collectionContext } from "../player/playlist/entries";
import { PlayButtons } from "../player/playlist/play-buttons";
import { follow } from "../player/playlist/playlist";
import { SelectionActions } from "../videos/selection-actions";
import { libraryVideo, Videos } from "../videos/video-actions";
import { ItemRow } from "./item-row";
import { CollectionMenuItems } from "./menu-items";
import { ordered, type Sort } from "./order";
import { type Organizer } from "./organizer";
import { createRename } from "./rename";
import styles from "./organize.module.css";

const sorts: { value: Sort; label: string }[] = [
  { value: "manual", label: "직접 지정" },
  { value: "addedNewest", label: "추가한 날짜 (최신순)" },
  { value: "addedOldest", label: "추가한 날짜 (오래된순)" },
  { value: "newest", label: "게시일 (최신순)" },
  { value: "oldest", label: "게시일 (오래된순)" },
];

export function CollectionScreen(props: {
  organizer: Organizer;
  library: LibrarySource;
  id: CollectionId;
}) {
  const collection = () => props.organizer.find(props.id);
  return (
    <Panel>
      <Show
        when={collection()}
        fallback={
          <Show
            when={props.organizer.loaded()}
            fallback={<ListPageSkeleton bar label="재생목록 불러오는 중" />}
          >
            <Page>
              <Empty
                icon="playlist"
                title="재생목록을 찾을 수 없어요"
                action={
                  <Button onClick={() => (location.hash = "playlists")}>재생목록 보기</Button>
                }
              >
                삭제된 재생목록이에요.
              </Empty>
            </Page>
          </Show>
        }
      >
        {(found) => (
          <Collection organizer={props.organizer} library={props.library} collection={found()} />
        )}
      </Show>
    </Panel>
  );
}

function Collection(props: {
  organizer: Organizer;
  library: LibrarySource;
  collection: CollectionDto;
}) {
  const [rename, startRename] = createRename(
    () => props.organizer,
    () => props.collection.id,
  );
  const [details, setDetails] = createSignal<Map<ItemId, LibraryItem>>();
  const [problem, setProblem] = createSignal<string>();
  const [attempt, setAttempt] = createSignal(0);
  const { deletion } = useContext(Videos);
  // Moving an item keeps the same items, so it reads nothing again.
  const members = createMemo(() => [...props.collection.items].sort().join(","));
  createEffect(
    () => [members(), attempt(), deletion.changed()] as const,
    ([joined]) => {
      let current = true;
      setProblem(undefined);
      props.organizer
        .source()
        .items(joined ? joined.split(",") : [])
        .then(
          (found) => {
            if (current) setDetails(new Map(found.map((item) => [item.id, item])));
          },
          (error: unknown) => {
            if (current) setProblem(String(error));
          },
        );
      return () => {
        current = false;
      };
    },
  );
  const id = () => props.collection.id;
  const sort = () => props.organizer.sort(id());
  const selection = createRowSelection({
    keys: () => shown(),
    // Holding a row that can move is the start of a drag.
    holds: () => !movable(),
  });
  const movable = () =>
    sort() === "manual" && props.collection.items.length > 1 && !selection.chosen();
  const shown = createMemo(() => ordered(props.collection, sort(), details() ?? new Map()));
  const context = createMemo(() => {
    const known = details();
    if (!known) return undefined;
    const { name } = props.collection;
    const list = { id: id(), name, items: shown(), manual: sort() === "manual" };
    return collectionContext(list, known, (item) => props.library.thumbnailUrl(item));
  });
  const cover = () => {
    const first = details()?.get(shown()[0] ?? "");
    return first ? props.library.thumbnailUrl(first) : undefined;
  };
  return (
    <ListPage
      image={cover()}
      kind={{ label: "재생목록", href: "#playlists" }}
      name={props.collection.name}
      rename={rename()}
      count={`영상 ${props.collection.items.length}개`}
      actions={
        <>
          <PlayButtons list={context()} />
          <Menu
            align="end"
            trigger={(trigger) => (
              <IconButton {...trigger} icon="more" label="재생목록 메뉴" variant="secondary" />
            )}
          >
            <CollectionMenuItems
              onRename={() => startRename()}
              onDelete={() =>
                void props.organizer.remove(id()).then((gone) => {
                  if (gone) location.hash = "playlists";
                })
              }
            />
          </Menu>
        </>
      }
    >
      <Show
        when={props.collection.items.length > 0}
        fallback={
          <Empty icon="playlistAdd" title="담긴 영상이 없어요">
            영상 메뉴에서 재생목록에 저장하면 여기에 나타나요.
          </Empty>
        }
      >
        <Show
          when={details()}
          fallback={
            <Show
              when={problem()}
              fallback={
                <div class={styles.waiting}>
                  <VideoRowsSkeleton
                    label="영상 불러오는 중"
                    count={props.collection.items.length}
                  />
                </div>
              }
            >
              {(message) => (
                <Alert
                  tone="danger"
                  title="영상을 불러오지 못했어요"
                  action={
                    <Button onClick={() => setAttempt((count) => count + 1)}>다시 시도</Button>
                  }
                >
                  <ErrorText error={message()} />
                </Alert>
              )}
            </Show>
          }
        >
          {(known) => (
            <>
              <ListBar
                chosen={selection.chosen()}
                all={shown()}
                onChoose={selection.setChosen}
                actions={(end) => {
                  const chosen = () => shown().filter((item) => selection.chosen()?.has(item));
                  return (
                    <SelectionActions
                      list={id()}
                      videos={chosen().flatMap((item) => {
                        const found = known().get(item);
                        return found ? [libraryVideo(found)] : [];
                      })}
                      onDone={end}
                    >
                      <IconButton
                        icon="takeOut"
                        label="재생목록에서 제거"
                        size="sm"
                        disabled={!chosen().length}
                        onClick={() => {
                          props.organizer.put(id(), chosen(), false);
                          end();
                        }}
                      />
                    </SelectionActions>
                  );
                }}
              >
                <Menu
                  trigger={(trigger) => (
                    <Button {...trigger} variant="float" size="lg" trailingIcon="chevronDown">
                      {sorts.find((option) => option.value === sort())?.label}
                    </Button>
                  )}
                >
                  <MenuRadio
                    value={sort()}
                    options={sorts}
                    onChange={(value) => props.organizer.setSort(id(), value)}
                  />
                </Menu>
              </ListBar>
              <SelectableList
                class={styles.list}
                selection={selection}
                onMove={movable() ? (from, to) => props.organizer.move(id(), from, to) : undefined}
              >
                <For each={shown()}>
                  {(item, index) => {
                    const lead = () => (
                      <>
                        <Show when={movable()}>
                          <DragHandle label={known().get(item)?.title ?? "없는 항목"} />
                        </Show>
                        <span class={styles.number}>{index() + 1}</span>
                      </>
                    );
                    const takeOut = () => (
                      <MenuItem
                        icon="close"
                        onSelect={() => props.organizer.put(id(), [item], false)}
                      >
                        재생목록에서 제거
                      </MenuItem>
                    );
                    return (
                      <Show
                        when={known().get(item)}
                        fallback={
                          <VideoRow
                            size="row"
                            lead={lead()}
                            title="아카이브에 없는 항목"
                            href={`#collection/${id()}`}
                            meta={null}
                            menu={takeOut}
                            selection={selection.of(item)}
                          />
                        }
                      >
                        {(found) => (
                          <ItemRow
                            item={found()}
                            library={props.library}
                            lead={lead()}
                            selection={selection.of(item)}
                            onFollow={() => follow(() => context()!, index())}
                          >
                            {takeOut()}
                          </ItemRow>
                        )}
                      </Show>
                    );
                  }}
                </For>
              </SelectableList>
            </>
          )}
        </Show>
      </Show>
    </ListPage>
  );
}
