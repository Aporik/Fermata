import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { CollectionDto, ItemId } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Icon } from "../ui/components/icon";
import { PageTitle } from "../ui/components/heading";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import { Page, Panel } from "../ui/layout/panel";
import { VideoCard } from "../ui/layout/video-card";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import type { Organizer } from "./organizer";
import { RenameDialog } from "./rename-dialog";
import styles from "./organize.module.css";

export function CollectionsScreen(props: { organizer: Organizer; library: LibrarySource }) {
  const [renaming, setRenaming] = createSignal<CollectionDto>();
  // Each collection shows its first item, which only changes when the first items do.
  const firsts = createMemo(() =>
    props.organizer
      .collections()
      .map((collection) => collection.items[0])
      .filter((item) => item !== undefined)
      .join(","),
  );
  const [covers, setCovers] = createSignal(new Map<ItemId, string | undefined>());
  createEffect(
    () => firsts(),
    (joined) => {
      let current = true;
      const ids = joined ? joined.split(",") : [];
      props.organizer
        .source()
        .items(ids)
        .then(
          (found) => {
            if (current)
              setCovers(new Map(found.map((item) => [item.id, props.library.thumbnailUrl(item)])));
          },
          () => undefined,
        );
      return () => {
        current = false;
      };
    },
  );
  const add = () => props.organizer.askForName([]);
  return (
    <Panel>
      <Page>
        <PageTitle
          count={props.organizer.collections().length}
          action={
            <Button variant="primary" size="sm" icon="add" onClick={add}>
              새 컬렉션
            </Button>
          }
        >
          컬렉션
        </PageTitle>
        <Show
          when={props.organizer.collections().length > 0}
          fallback={
            <Show
              when={props.organizer.loaded()}
              fallback={<VideoGridSkeleton label="컬렉션 불러오는 중" />}
            >
              <Empty icon="collection" title="컬렉션이 없어요">
                항목을 원하는 순서로 모아 두세요.
              </Empty>
            </Show>
          }
        >
          <div class={styles.grid}>
            <VideoGrid>
              <For each={props.organizer.collections()} keyed={(collection) => collection.id}>
                {(collection) => (
                  <VideoCard
                    title={collection().name}
                    href={`#collection/${collection().id}`}
                    image={covers().get(collection().items[0] ?? "")}
                    badge={
                      <>
                        <Icon name="collection" size={13} />
                        {collection().items.length}개
                      </>
                    }
                    meta={<span>항목 {collection().items.length}개</span>}
                    stack
                    menuLabel="컬렉션 메뉴"
                    menu={() => (
                      <>
                        <MenuItem icon="edit" onSelect={() => setRenaming(collection())}>
                          이름 변경
                        </MenuItem>
                        <MenuSeparator />
                        <MenuItem
                          icon="trash"
                          danger
                          onSelect={() => void props.organizer.remove(collection().id)}
                        >
                          삭제
                        </MenuItem>
                      </>
                    )}
                  />
                )}
              </For>
            </VideoGrid>
          </div>
        </Show>
      </Page>
      <RenameDialog
        name={renaming()?.name}
        onClose={() => setRenaming(undefined)}
        onSave={(name) => {
          const collection = renaming();
          if (collection) props.organizer.rename(collection.id, name);
        }}
      />
    </Panel>
  );
}
