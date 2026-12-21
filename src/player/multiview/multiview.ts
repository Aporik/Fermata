import { createSignal } from "solid-js";
import type { ItemId } from "../../desktop/bindings";

/** A video on the multiview stage. The title names it before it is read. */
export interface Entry {
  /** The item ID, or the YouTube video ID where Fermata lists no such item. */
  id: ItemId;
  title: string;
  /** The YouTube video that plays online. Without it, the item plays its saved file. */
  online?: string;
}

// The stage outlives the page, so items can be added from any screen until Fermata quits.
const [entries, setEntries] = createSignal<Entry[]>([]);
const [layoutIndex, setLayoutIndex] = createSignal(0);
const [solo, setSolo] = createSignal(true);
/** The items with sound. Until the person chooses, `solo` does. */
const [chosenLoud, setChosenLoud] = createSignal<ItemId[]>();

export const multiview = {
  /** In the order of the cells. */
  entries,
  has: (id: ItemId) => entries().some((entry) => entry.id === id),
  toggle(entry: Entry) {
    if (multiview.has(entry.id)) multiview.remove(entry.id);
    else {
      setEntries([...entries(), entry]);
      setLayoutIndex(0);
    }
  },
  remove(id: ItemId) {
    setEntries(entries().filter((entry) => entry.id !== id));
    // Each count has its own layouts, so a new count starts from its first.
    setLayoutIndex(0);
    const chosen = chosenLoud();
    if (chosen) setChosenLoud(chosen.filter((other) => other !== id));
  },
  /** Takes the title that the player read. */
  rename(id: ItemId, title: string) {
    setEntries(entries().map((entry) => (entry.id === id ? { ...entry, title } : entry)));
  },
  swap(from: number, to: number) {
    const next = [...entries()];
    const moved = next[from];
    const other = next[to];
    if (!moved || !other || from === to) return;
    next[from] = other;
    next[to] = moved;
    setEntries(next);
  },
  clear() {
    setEntries([]);
    setLayoutIndex(0);
    setChosenLoud(undefined);
  },
  layoutIndex,
  setLayoutIndex,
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
