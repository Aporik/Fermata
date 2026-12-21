import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { CollectionDto, CollectionId, ItemId, LibraryItem } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { DragHandle } from "../ui/components/drag-handle";
import { Empty } from "../ui/components/empty";
import { Menu, MenuItem, MenuRadio } from "../ui/components/menu";
import { ListPage } from "../ui/layout/list-page";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRowsSkeleton } from "../ui/layout/result-row";
import { VideoRow } from "../ui/layout/video-row";
import { publishedTime } from "../channels/date";
import { collectionContext } from "../player/playlist/entries";
import { PlayButtons } from "../player/playlist/play-buttons";
import { follow } from "../player/playlist/playlist";
import { ItemRow } from "./item-row";
import { CollectionMenuItems } from "./collection-grid";
import { fail, type Organizer, type Sort } from "./organizer";
import styles from "./organize.module.css";

const sorts: { value: Sort; label: string }[] = [
  { value: "manual", label: "직접 지정" },
  { value: "newest", label: "게시일 (최신순)" },
  { value: "oldest", label: "게시일 (오래된순)" },
];

/** The items in the order `sort` shows them, with those without a date last. */
function sorted(items: ItemId[], sort: Sort, known: Map<ItemId, LibraryItem>) {
  if (sort === "manual") return items;
  const time = (item: ItemId) => publishedTime(known.get(item)?.published ?? null);
  const missing = sort === "newest" ? -Infinity : Infinity;
  const sign = sort === "newest" ? -1 : 1;
  const times = new Map(items.map((item) => [item, time(item) ?? missing]));
  return [...items].sort((a, b) => {
    const [before, after] = [times.get(a)!, times.get(b)!];
    return before === after ? 0 : sign * (before < after ? -1 : 1);
  });
}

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
          <Page>
            <Show
              when={props.organizer.loaded()}
              fallback={<ResultRowsSkeleton label="재생목록 불러오는 중" />}
            >
              <Empty
                icon="playlist"
                title="재생목록을 찾을 수 없어요"
                action={
                  <Button onClick={() => (location.hash = "playlists")}>재생목록 보기</Button>
                }
              >
                삭제된 재생목록이에요.
              </Empty>
            </Show>
          </Page>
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
  const [renaming, setRenaming] = createSignal(false);
  const [details, setDetails] = createSignal<Map<ItemId, LibraryItem>>();
  const [problem, setProblem] = createSignal<string>();
  const [attempt, setAttempt] = createSignal(0);
  // Moving an item keeps the same items, so it reads nothing again.
  const members = createMemo(() => [...props.collection.items].sort().join(","));
  createEffect(
    () => [members(), attempt()] as const,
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
  const movable = () => sort() === "manual" && props.collection.items.length > 1;
  const shown = createMemo(() => sorted(props.collection.items, sort(), details() ?? new Map()));
  const context = createMemo(() => {
    const known = details();
    if (!known) return undefined;
    const { name } = props.collection;
    return collectionContext({ name, items: shown() }, known, (item) =>
      props.library.thumbnailUrl(item),
    );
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
      rename={
        renaming()
          ? {
              label: "재생목록 이름",
              onEnd: (name) => {
                setRenaming(false);
                if (name) props.organizer.rename(id(), name);
              },
            }
          : undefined
      }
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
              onRename={() => setRenaming(true)}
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
                <div class={styles.list}>
                  <ResultRowsSkeleton label="영상 불러오는 중" />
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
                  {message()}
                </Alert>
              )}
            </Show>
          }
        >
          {(known) => (
            <>
              <Menu
                trigger={(trigger) => (
                  <Button {...trigger} size="lg" trailingIcon="chevronDown">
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
              <ol class={styles.list}>
                <For each={shown()}>
                  {(item, index) => {
                    const lead = () => (
                      <>
                        <Show when={movable()}>
                          <DragHandle
                            label={known().get(item)?.title ?? "없는 항목"}
                            onMove={(from, to) => props.organizer.move(id(), from, to)}
                          />
                        </Show>
                        <span class={styles.number}>{index() + 1}</span>
                      </>
                    );
                    const takeOut = () => (
                      <MenuItem icon="close" onSelect={() => props.organizer.takeOut(id(), item)}>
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
                          />
                        }
                      >
                        {(found) => (
                          <ItemRow
                            item={found()}
                            library={props.library}
                            lead={lead()}
                            onProblem={(error) => fail(error, "열지 못했어요.")}
                            onFollow={() => follow(() => context()!, index())}
                          >
                            {takeOut()}
                          </ItemRow>
                        )}
                      </Show>
                    );
                  }}
                </For>
              </ol>
            </>
          )}
        </Show>
      </Show>
    </ListPage>
  );
}
