import { toast } from "@ui-sdk/solid/toast";
import { createContext, createSignal, createStore, reconcile, useContext } from "solid-js";
import type { CollectionDto, CollectionId, ItemId } from "../desktop/bindings";
import { confirm } from "../ui/components/dialog";
import { fold } from "./fold";
import { arranged, type Sort } from "./order";
import type { OrganizeSource } from "./source";

/** The person's own lists, shared by every screen that shows an item. */
export type Organizer = ReturnType<typeof createOrganizer>;

/** Whether every one of `items` is in the list. */
export function holdsAll(collection: CollectionDto, items: ItemId[]) {
  const held = new Set(collection.items);
  return items.every((item) => held.has(item));
}

export const Organize = createContext<Organizer>();

/** The organizer of the app. Screens outside the app, such as previews of one screen, have none. */
export const useOrganizer = () => useContext(Organize);

export function fail(error: unknown, title = "저장하지 못했어요.") {
  toast.error(title, { description: String(error) });
}

export function createOrganizer(options: { source: () => OrganizeSource }) {
  const source = () => options.source();
  const [state, setState] = createStore<{
    collections: CollectionDto[];
    /** The order each list shows in until the app quits. Its own order when absent. */
    sorts: Record<CollectionId, Sort>;
  }>({ collections: [], sorts: {} });
  /** The items a new list starts with, while its dialog is open. */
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
   * Reads the lists again. An answer is kept only when no edit was queued behind
   * it, since the screen already shows such an edit and the answer does not. A dropped answer is
   * read again once those edits land.
   */
  function reload() {
    stale = false;
    return enqueue(async () => {
      const collections = await source()
        .collections()
        .finally(() => setLoaded(true));
      if (pending > 1) {
        stale = true;
        return;
      }
      setState((draft) => {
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

  const find = (id: CollectionId) => state.collections.find((collection) => collection.id === id);

  /**
   * Saves `edit` of a collection's name and items. A new name changes where it sorts.
   */
  function update(
    id: CollectionId,
    edit: (draft: Pick<CollectionDto, "name" | "items" | "added">) => void,
  ) {
    const current = find(id);
    if (!current) return;
    const next = { name: current.name, items: [...current.items], added: { ...current.added } };
    edit(next);
    const held = new Set(next.items);
    for (const item of Object.keys(next.added)) if (!held.has(item)) delete next.added[item];
    setState((draft) => {
      const collection = draft.collections.find((other) => other.id === id);
      if (!collection) return;
      collection.name = next.name;
      collection.items.splice(0, collection.items.length, ...next.items);
      collection.added = next.added;
    });
    if (next.name !== current.name) sortCollections();
    void enqueue(() => source().updateCollection(id, next.name, next.items, next.added)).catch(
      recover,
    );
  }

  /** Takes items out at once. The toast puts them back where they were. */
  function takeOut(id: CollectionId, items: ItemId[]) {
    const collection = find(id);
    if (!collection) return;
    const leaving = new Set(items);
    const taken = [...collection.items.entries()].filter(([, item]) => leaving.has(item));
    const added = { ...collection.added };
    if (taken.length === 0) return;
    update(id, (draft) => {
      draft.items = draft.items.filter((item) => !leaving.has(item));
    });
    toast.success("재생목록에서 제거했어요.", {
      description: collection.name,
      action: {
        label: "되돌리기",
        onAction: () =>
          update(id, (draft) => {
            const held = new Set(draft.items);
            for (const [index, item] of taken) {
              if (held.has(item)) continue;
              draft.items.splice(Math.min(index, draft.items.length), 0, item);
              const at = added[item];
              if (at) draft.added[item] = at;
            }
          }),
      },
    });
  }

  return {
    source,
    enqueue,
    load: reload,
    loaded,
    collections: () => state.collections,
    find,
    sort: (id: CollectionId): Sort => state.sorts[id] ?? "manual",
    setSort: (id: CollectionId, sort: Sort) =>
      setState((draft) => {
        draft.sorts[id] = sort;
      }),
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
    /** Puts `items` in this order among the places they hold. */
    arrange: (id: CollectionId, items: ItemId[]) =>
      update(id, (draft) => {
        draft.items = arranged(draft.items, items);
      }),
    /** Adds the items that are missing at the end, or takes them out. */
    put(id: CollectionId, items: ItemId[], inside: boolean) {
      if (!inside) return takeOut(id, items);
      update(id, (draft) => {
        const held = new Set(draft.items);
        const now = new Date().toISOString();
        for (const item of new Set(items)) {
          if (held.has(item)) continue;
          draft.items.push(item);
          draft.added[item] = now;
        }
      });
    },
    /** Asks first, since a deleted list cannot come back. Resolves `true` once it is gone. */
    async remove(id: CollectionId) {
      const collection = find(id);
      if (!collection) return false;
      const agreed = await confirm({
        title: `'${collection.name}' 재생목록을 삭제할까요?`,
        description: "재생목록만 지워요. 영상은 그대로 남아요.",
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
