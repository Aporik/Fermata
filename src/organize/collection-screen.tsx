import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { CollectionDto, CollectionId, ItemId, LibraryItem } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { Button, IconButton } from "../ui/components/button";
import { DragHandle } from "../ui/components/drag-handle";
import { Empty } from "../ui/components/empty";
import { PageTitle } from "../ui/components/heading";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { Page, Panel } from "../ui/layout/panel";
import { VideoRow } from "../ui/layout/video-row";
import { ItemRow } from "./item-row";
import { fail, type Organizer } from "./organizer";
import { RenameDialog } from "./rename-dialog";
import styles from "./organize.module.css";

export function CollectionScreen(props: {
  organizer: Organizer;
  library: LibrarySource;
  id: CollectionId;
}) {
  const collection = () => props.organizer.find(props.id);
  return (
    <Panel>
      <Page>
        <Show
          when={collection()}
          fallback={
            <Empty
              icon="collection"
              title="컬렉션을 찾을 수 없어요"
              action={<Button onClick={() => (location.hash = "collections")}>컬렉션 보기</Button>}
            >
              삭제했거나 아직 불러오는 중이에요.
            </Empty>
          }
        >
          {(found) => (
            <Collection organizer={props.organizer} library={props.library} collection={found()} />
          )}
        </Show>
      </Page>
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
  // Moving an item keeps the same items, so it reads nothing again.
  const members = createMemo(() => [...props.collection.items].sort().join(","));
  createEffect(
    () => members(),
    (joined) => {
      let current = true;
      props.organizer
        .source()
        .items(joined ? joined.split(",") : [])
        .then(
          (found) => {
            if (current) setDetails(new Map(found.map((item) => [item.id, item])));
          },
          (error: unknown) => fail(error, "컬렉션을 불러오지 못했어요."),
        );
      return () => {
        current = false;
      };
    },
  );
  const id = () => props.collection.id;
  return (
    <>
      <PageTitle
        parent={{ label: "컬렉션", href: "#collections" }}
        count={props.collection.items.length}
        action={
          <Menu
            align="end"
            trigger={(trigger) => (
              <IconButton {...trigger} icon="more" label="컬렉션 메뉴" variant="secondary" />
            )}
          >
            <MenuItem icon="edit" onSelect={() => setRenaming(true)}>
              이름 변경
            </MenuItem>
            <MenuSeparator />
            <MenuItem
              icon="trash"
              danger
              onSelect={() =>
                void props.organizer.remove(id()).then((gone) => {
                  if (gone) location.hash = "collections";
                })
              }
            >
              삭제
            </MenuItem>
          </Menu>
        }
      >
        {props.collection.name}
      </PageTitle>
      <Show
        when={props.collection.items.length > 0}
        fallback={
          <Empty icon="collection" title="담긴 항목이 없어요">
            항목 메뉴에서 이 컬렉션에 저장하면 여기에 나타나요.
          </Empty>
        }
      >
        <Show when={details()}>
          {(known) => (
            <ol class={styles.list}>
              <For each={props.collection.items}>
                {(item, index) => {
                  const lead = () => (
                    <>
                      <DragHandle
                        label={known().get(item)?.title ?? "없는 항목"}
                        onMove={(from, to) => props.organizer.move(id(), from, to)}
                      />
                      <span class={styles.number}>{index() + 1}</span>
                    </>
                  );
                  const takeOut = () => (
                    <MenuItem icon="close" onSelect={() => props.organizer.takeOut(id(), item)}>
                      컬렉션에서 빼기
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
                        >
                          {takeOut()}
                        </ItemRow>
                      )}
                    </Show>
                  );
                }}
              </For>
            </ol>
          )}
        </Show>
      </Show>
      <Show when={renaming()}>
        <RenameDialog
          name={props.collection.name}
          onClose={() => setRenaming(false)}
          onSave={(name) => props.organizer.rename(id(), name)}
        />
      </Show>
    </>
  );
}
