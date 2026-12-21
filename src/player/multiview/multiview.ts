import { createSignal } from "solid-js";
import type { ItemId } from "../../desktop/bindings";
import {
  boxOf,
  CHAT_SIZES,
  drop,
  newBox,
  nudged,
  put,
  rectOf,
  swapped,
  VIDEO_SIZES,
  type Box,
  type Boxes,
} from "./grid";
import { layoutsFor, type Rect } from "./layouts";

/** A video on the multiview stage. The title names it before it is read. */
export interface Entry {
  /** The item ID, or the YouTube video ID where Fermata lists no such item. */
  id: ItemId;
  title: string;
  /** The YouTube video that plays online. Without it, the item plays its saved file. */
  online?: string;
  /** The online video airs now, as its player last reported. */
  live?: boolean;
}

/** A cell with the chat of one video on the stage. */
export interface Chat {
  id: string;
  of: ItemId;
}

// The stage outlives the page, so items can be added from any screen until Fermata quits.
const [entries, setEntries] = createSignal<Entry[]>([]);
const [chats, setChats] = createSignal<Chat[]>([]);
const [layoutIndex, setLayoutIndex] = createSignal(0);
/** Where the person moved the cells to. Until then the layout places them. */
const [placed, setPlaced] = createSignal<Boxes>();
/** Where a cell shows while it is dragged. */
const [dragged, setDragged] = createSignal<{ id: string; box: Box }>();
const [solo, setSolo] = createSignal(true);
/** The items with sound. Until the person chooses, `solo` does. */
const [chosenLoud, setChosenLoud] = createSignal<ItemId[]>();
let chatCount = 0;

const layouts = () => layoutsFor(Math.max(entries().length, 1), chats().length);

/** The place of each cell, by its ID. */
function rects(): Record<string, Rect> {
  const own = placed();
  if (own) return Object.fromEntries(Object.entries(own).map(([id, box]) => [id, rectOf(box)]));
  const layout = layouts()[layoutIndex()];
  return Object.fromEntries(
    [...entries(), ...chats()].map((cell, index) => [cell.id, layout[index]]),
  );
}

const boxes = (): Boxes =>
  placed() ?? Object.fromEntries(Object.entries(rects()).map(([id, rect]) => [id, boxOf(rect)]));

/** Keeps moved cells where they are and finds the new one room, or returns to the first layout. */
function placeNew(id: string, sizes: { width: number; height: number }[]) {
  const own = placed();
  const box = own && newBox(own, sizes);
  setPlaced(box && { ...own, [id]: box });
  setLayoutIndex(0);
}

/** Each count has its own layouts, so a new count starts from its first. */
function placeWithout(gone: string[]) {
  const left = Object.entries(placed() ?? {}).filter(([id]) => !gone.includes(id));
  setPlaced(left.length ? Object.fromEntries(left) : undefined);
  setLayoutIndex(0);
}

/** `drop` and `nudged` return what they got when nothing moved, which leaves a layout chosen. */
function change(edit: (before: Boxes) => Boxes) {
  const before = boxes();
  const next = edit(before);
  if (next !== before) setPlaced(next);
}

export const multiview = {
  /** In the order of the cells. */
  entries,
  chats,
  has: (id: ItemId) => entries().some((entry) => entry.id === id),
  toggle(entry: Entry) {
    if (multiview.has(entry.id)) multiview.remove(entry.id);
    else {
      placeNew(entry.id, VIDEO_SIZES);
      setEntries([...entries(), entry]);
    }
  },
  /** Takes a video off, and its chat with it. */
  remove(id: ItemId) {
    const own = chats().filter((chat) => chat.of === id);
    placeWithout([id, ...own.map((chat) => chat.id)]);
    setEntries(entries().filter((entry) => entry.id !== id));
    setChats(chats().filter((chat) => chat.of !== id));
    const chosen = chosenLoud();
    if (chosen) setChosenLoud(chosen.filter((other) => other !== id));
  },
  /** Takes what the player read about its video. */
  update(id: ItemId, read: Pick<Entry, "title" | "live">) {
    setEntries(entries().map((entry) => (entry.id === id ? { ...entry, ...read } : entry)));
  },
  hasChat: (id: ItemId) => chats().some((chat) => chat.of === id),
  toggleChat(of: ItemId) {
    const open = chats().find((chat) => chat.of === of);
    if (open) multiview.removeChat(open.id);
    else {
      const id = `chat:${++chatCount}`;
      placeNew(id, CHAT_SIZES);
      setChats([...chats(), { id, of }]);
    }
  },
  removeChat(id: string) {
    placeWithout([id]);
    setChats(chats().filter((chat) => chat.id !== id));
  },
  /** Shows another video's chat in a cell. A cell that shows it already takes this one's. */
  setChatOf(id: string, of: ItemId) {
    const before = chats().find((chat) => chat.id === id)?.of;
    if (before === undefined) return;
    setChats(
      chats().map((chat) => {
        if (chat.id === id) return { ...chat, of };
        return chat.of === of ? { ...chat, of: before } : chat;
      }),
    );
  },
  /** Trades the places of two cells. Two videos keep the chosen layout. */
  swap(a: string, b: string) {
    const from = entries().findIndex((entry) => entry.id === a);
    const to = entries().findIndex((entry) => entry.id === b);
    if (placed() || from < 0 || to < 0) {
      change((before) => swapped(before, a, b));
      return;
    }
    setEntries(entries().with(from, entries()[to]).with(to, entries()[from]));
  },
  clear() {
    setEntries([]);
    setChats([]);
    setPlaced(undefined);
    setLayoutIndex(0);
    setChosenLoud(undefined);
  },
  layouts,
  /** `undefined` once the person moved a cell. */
  layoutIndex: () => (placed() ? undefined : layoutIndex()),
  setLayoutIndex(index: number) {
    setPlaced(undefined);
    setLayoutIndex(index);
  },
  rects,
  /** Where a cell shows, also while it is dragged. */
  rect(id: string): Rect | undefined {
    const now = dragged();
    return now?.id === id ? rectOf(now.box) : rects()[id];
  },
  box: (id: string): Box | undefined => boxes()[id],
  dragged,
  drag: setDragged,
  drop: (id: string, box: Box) => change((before) => drop(before, id, box)),
  /** Unlike a move, a resize never trades places. */
  resize: (id: string, box: Box) => change((before) => put(before, id, box)),
  nudge: (id: string, dx: number, dy: number) => change((before) => nudged(before, id, dx, dy)),
  /** Whether turning one item's sound on turns the others off. */
  solo,
  setSolo(on: boolean) {
    if (on) setChosenLoud(multiview.loud().slice(0, 1));
    setSolo(on);
  },
  loud: (): ItemId[] =>
    chosenLoud() ?? (solo() ? entries().slice(0, 1) : entries()).map((entry) => entry.id),
  toggleSound(id: ItemId) {
    const loud = multiview.loud();
    if (loud.includes(id)) setChosenLoud(loud.filter((other) => other !== id));
    else setChosenLoud(solo() ? [id] : [...loud, id]);
  },
};
