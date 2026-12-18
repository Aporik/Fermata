import { toast } from "@ui-sdk/solid/toast";
import { createContext, createSignal, createStore, reconcile, useContext } from "solid-js";
import type { CollectionDto, CollectionId, ItemId } from "../desktop/bindings";
import { confirm } from "../ui/components/dialog";
import { fold } from "./fold";
import type { OrganizeSource } from "./source";

/** Favorites and collections, shared by every screen that shows an item. */
export type Organizer = ReturnType<typeof createOrganizer>;

export const Organize = createContext<Organizer>();

/** The organizer of the app. Screens outside the app, such as previews of one screen, have none. */
export const useOrganizer = () => useContext(Organize);

export function fail(error: unknown, title = "저장하지 못했어요.") {
  toast.error(title, { description: String(error) });
}

export function createOrganizer(options: { source: () => OrganizeSource }) {
  const source = () => options.source();
  const [state, setState] = createStore<{
    favorites: Record<ItemId, true>;
    collections: CollectionDto[];
  }>({ favorites: {}, collections: [] });
  /** The items a new collection starts with, while its dialog is open. */
  const [naming, setNaming] = createSignal<ItemId[]>();

  /** Set once the first read lands, so screens show skeletons until then. */
  const [loaded, setLoaded] = createSignal(false);

  // Reads and edits run one at a time, in the order the person made them, so a read never returns
  // what a queued edit replaces, and a later edit always lands last.
  let queue: Promise<unknown> = Promise.resolve();
  let pending = 0;
  /** An edit failed, so the screen may show what the Archive does not hold. */
  let stale = false;
  function enqueue<T>(task: () => Promise<T>) {
    pending += 1;
    const run = queue.then(task).finally(() => {
      pending -= 1;
      if (pending === 0 && stale)
        void reload().catch((error: unknown) => fail(error, "다시 읽지 못했어요."));
    });
    queue = run.catch(() => undefined);
    return run;
  }

  /**
   * Reads favorites and collections again. An answer is kept only when no edit was queued behind
   * it, since the screen already shows such an edit and the answer does not. A dropped answer is
   * read again once those edits land.
   */
  function reload() {
    stale = false;
    return enqueue(async () => {
      const [favorites, collections] = await Promise.all([
        source().favorites(),
        source().collections(),
      ]).finally(() => setLoaded(true));
      if (pending > 1) {
        stale = true;
        return;
      }
      setState((draft) => {
        draft.favorites = Object.fromEntries(favorites.map((item) => [item.id, true]));
        reconcile(collections, "id")(draft.collections);
      });
    });
  }

  /** Shows the failure and reads again once the queue is empty. */
  function recover(error: unknown) {
    fail(error);
    stale = true;
  }

  /** Sorts as the Archive lists them, by folded name and then ID. */
  function sortCollections() {
    const key = (collection: CollectionDto) => [fold(collection.name), collection.id] as const;
    setState((draft) => {
      draft.collections.sort((a, b) => {
        const [aName, aId] = key(a);
        const [bName, bId] = key(b);
        return aName < bName ? -1 : aName > bName ? 1 : aId < bId ? -1 : aId > bId ? 1 : 0;
      });
    });
  }

  function setFavorite(item: ItemId, favorite: boolean) {
    setState((draft) => {
      if (favorite) draft.favorites[item] = true;
      else delete draft.favorites[item];
    });
    void enqueue(() => source().setFavorite(item, favorite)).catch(recover);
  }

  const find = (id: CollectionId) => state.collections.find((collection) => collection.id === id);

  /** Saves `edit` of a collection's name and items. A new name changes where it sorts. */
  function update(id: CollectionId, edit: (draft: { name: string; items: ItemId[] }) => void) {
    const current = find(id);
    if (!current) return;
    const next = { name: current.name, items: [...current.items] };
    edit(next);
    setState((draft) => {
      const collection = draft.collections.find((other) => other.id === id);
      if (!collection) return;
      collection.name = next.name;
      collection.items.splice(0, collection.items.length, ...next.items);
    });
    if (next.name !== current.name) sortCollections();
    void enqueue(() => source().updateCollection(id, next.name, next.items)).catch(recover);
  }

  return {
    source,
    enqueue,
    load: reload,
    loaded,
    isFavorite: (item: ItemId) => state.favorites[item] === true,
    setFavorite,
    /** Clears the mark at once. The toast puts it back. */
    unfavorite(item: ItemId) {
      setFavorite(item, false);
      toast.success("즐겨찾기에서 뺐어요.", {
        action: { label: "되돌리기", onAction: () => setFavorite(item, true) },
      });
    },
    collections: () => state.collections,
    find,
    /** Opens `NewCollectionDialog`, for a menu that closes before the name is typed. */
    askForName: (items: ItemId[]) => setNaming(items),
    naming,
    endNaming: () => setNaming(undefined),
    async create(name: string, items: ItemId[]) {
      try {
        const created = await enqueue(() => source().createCollection(name, items));
        setState((draft) => {
          draft.collections.push(created);
        });
        sortCollections();
        return created;
      } catch (error) {
        recover(error);
        return undefined;
      }
    },
    rename: (id: CollectionId, name: string) =>
      update(id, (draft) => {
        draft.name = name;
      }),
    move: (id: CollectionId, from: number, to: number) =>
      update(id, (draft) => {
        const [moved] = draft.items.splice(from, 1);
        draft.items.splice(to, 0, moved);
      }),
    put(id: CollectionId, items: ItemId[], inside: boolean) {
      update(id, (draft) => {
        draft.items = inside
          ? [...draft.items, ...items.filter((item) => !draft.items.includes(item))]
          : draft.items.filter((item) => !items.includes(item));
      });
    },
    /** Takes an item out at once. The toast puts it back where it was. */
    takeOut(id: CollectionId, item: ItemId) {
      const collection = find(id);
      const index = collection?.items.indexOf(item) ?? -1;
      if (!collection || index < 0) return;
      update(id, (draft) => {
        draft.items.splice(index, 1);
      });
      toast.success("컬렉션에서 뺐어요.", {
        description: collection.name,
        action: {
          label: "되돌리기",
          onAction: () =>
            update(id, (draft) => {
              if (!draft.items.includes(item))
                draft.items.splice(Math.min(index, draft.items.length), 0, item);
            }),
        },
      });
    },
    /** Asks first, since a deleted collection cannot come back. Resolves `true` once it is gone. */
    async remove(id: CollectionId) {
      const collection = find(id);
      if (!collection) return false;
      const agreed = await confirm({
        title: `'${collection.name}' 컬렉션을 삭제할까요?`,
        description: "삭제한 컬렉션은 되돌릴 수 없어요. 담긴 항목은 그대로 남아요.",
        confirmLabel: "삭제",
        danger: true,
      });
      if (!agreed) return false;
      try {
        await enqueue(() => source().deleteCollection(id));
      } catch (error) {
        recover(error);
        return false;
      }
      setState((draft) => {
        const index = draft.collections.findIndex((other) => other.id === id);
        if (index >= 0) draft.collections.splice(index, 1);
      });
      return true;
    },
  };
}
