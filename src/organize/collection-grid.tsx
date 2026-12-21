import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { CollectionDto, ItemId } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { Empty } from "../ui/components/empty";
import { Icon } from "../ui/components/icon";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import { VideoCard } from "../ui/layout/video-card";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import type { Organizer } from "./organizer";

/** The person's own lists, as cards. */
export function CollectionGrid(props: { organizer: Organizer; library: LibrarySource }) {
  // Each list shows its first item, which only changes when the first items do.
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
      props.organizer
        .source()
        .items(joined ? joined.split(",") : [])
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
  return (
    <Show
      when={props.organizer.collections().length > 0}
      fallback={
        <Show
          when={props.organizer.loaded()}
          fallback={<VideoGridSkeleton label="재생목록 불러오는 중" />}
        >
          <Empty icon="playlistAdd" title="재생목록이 없어요">
            영상 메뉴에서 저장해 만들 수 있어요.
          </Empty>
        </Show>
      }
    >
      <VideoGrid>
        <For each={props.organizer.collections()} keyed={(collection) => collection.id}>
          {(collection) => (
            <CollectionCard
              organizer={props.organizer}
              collection={collection()}
              image={covers().get(collection().items[0] ?? "")}
            />
          )}
        </For>
      </VideoGrid>
    </Show>
  );
}

function CollectionCard(props: {
  organizer: Organizer;
  collection: CollectionDto;
  image: string | undefined;
}) {
  const [renaming, setRenaming] = createSignal(false);
  return (
    <VideoCard
      title={props.collection.name}
      rename={
        renaming()
          ? {
              label: "재생목록 이름",
              onEnd: (name) => {
                setRenaming(false);
                if (name) props.organizer.rename(props.collection.id, name);
              },
            }
          : undefined
      }
      href={`#collection/${props.collection.id}`}
      image={props.image}
      badge={
        <>
          <Icon name="playlist" size={13} />
          {props.collection.items.length}개
        </>
      }
      meta={<span>영상 {props.collection.items.length}개</span>}
      stack
      menuLabel="재생목록 메뉴"
      menu={() => (
        <CollectionMenuItems
          onRename={() => setRenaming(true)}
          onDelete={() => void props.organizer.remove(props.collection.id)}
        />
      )}
    />
  );
}

export function CollectionMenuItems(props: { onRename: () => void; onDelete: () => void }) {
  return (
    <>
      <MenuItem icon="edit" onSelect={() => props.onRename()}>
        이름 바꾸기
      </MenuItem>
      <MenuSeparator />
      <MenuItem icon="trash" danger onSelect={() => props.onDelete()}>
        재생목록 삭제
      </MenuItem>
    </>
  );
}
