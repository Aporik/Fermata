import { createSignal } from "solid-js";
import type { CollectionId, ItemId } from "../../desktop/bindings";
import type { Video } from "../../videos/video-actions";
import { autoplay } from "./autoplay";

type Repeat = "off" | "list" | "one";

/** Where an occurrence plays: its saved media, else online. */
export interface Play {
  item: ItemId;
  online: boolean;
}

export function playHref(play: Play): string {
  return `#play/${play.item}${play.online ? "/online" : ""}`;
}

function samePlay(a: Play | null | undefined, b: Play) {
  return a?.item === b.item && a.online === b.online;
}

/** One occurrence in the list Watch was opened from. */
export interface Entry {
  /** `null` where it cannot play, which the list dims and playback skips. */
  play: Play | null;
  /** `null` where the Archive holds no such item. */
  item: ItemId | null;
  /** What the menu of its row is about. */
  video?: Video;
  title: string;
  channel: string | null;
  image?: string;
}

/** The ordered list Watch was opened from, as it stood then, or the one `video` opened directly. */
export interface Context {
  kind: "playlist" | "channel" | "search" | "video";
  name: string;
  entries: Entry[];
  /**
   * The person's own list that `entries` came from. What they take out or put back there follows
   * here, and so does its order when it opened in the order the list keeps, as `manual`.
   */
  own?: { id: CollectionId; manual: boolean };
}

export interface Playlist extends Context {
  /** The page the list was opened from. */
  href?: string;
  /** Entry indices in the list's own order. */
  base: number[];
  /** Entry indices in play order. */
  order: number[];
  /** Where in `order` the playing occurrence is. */
  at: number;
  repeat: Repeat;
  shuffled: boolean;
  /** Entries that failed to play, which this context never plays again. */
  failed: number[];
  /** Names the play under way. Each switch, even to the same item, takes a new one. */
  turn: number;
  /** Names the context from where it began, as the turn of its first play. */
  run: number;
  /** The play under way starts its item over, as repeat does. */
  restart: boolean;
  /** The person chose the play under way, rather than playback reaching it. */
  picked: boolean;
}

/** Starts a context at the entry `index`, unless that entry cannot play. */
export function begin(context: Context, index: number, turn: number): Playlist | undefined {
  if (!context.entries[index]?.play) return undefined;
  const base = context.entries.map((_, place) => place);
  return {
    ...context,
    base,
    order: base,
    at: index,
    repeat: "off",
    shuffled: false,
    failed: [],
    turn,
    run: turn,
    restart: false,
    picked: true,
  };
}

/** Whether Watch shows the list and goes through it. */
export function listed(state: Playlist): boolean {
  return state.kind === "playlist" || (state.kind !== "video" && autoplay());
}

/** The occurrence at `at`, with where it plays. */
export function playingEntry(state: Playlist): { index: number; play: Play } | undefined {
  const index = state.order[state.at];
  const play = index === undefined ? undefined : state.entries[index]?.play;
  return index !== undefined && play ? { index, play } : undefined;
}

/** The occurrence at `at` failed, and nothing else could play. */
export function stuck(state: Playlist): boolean {
  return state.failed.includes(state.order[state.at]);
}

/** An entry that can play now. */
function open(state: Playlist, index: number) {
  return state.entries[index]?.play != null && !state.failed.includes(index);
}

/** Where in `order` the next occurrence that can play is. `wrap` reaches `at` itself last. */
function following(state: Playlist, wrap: boolean): number | undefined {
  const count = state.order.length;
  for (let moved = 1; moved < count || (wrap && moved <= count); moved++) {
    const at = state.at + moved;
    if (!wrap && at >= count) return undefined;
    const place = at % count;
    if (open(state, state.order[place])) return place;
  }
  return undefined;
}

/**
 * Where in `order` the person's previous (-1) or next (1) step goes, past what cannot play. The
 * list wraps while it repeats.
 */
export function neighbor(state: Playlist, step: -1 | 1): number | undefined {
  const count = state.order.length;
  for (let moved = 1; moved < count; moved++) {
    const at = state.at + step * moved;
    if (state.repeat !== "list" && (at < 0 || at >= count)) return undefined;
    const place = (at + count) % count;
    if (open(state, state.order[place])) return place;
  }
  return undefined;
}

function playAt(state: Playlist, at: number, picked = false): Playlist {
  return {
    ...state,
    at,
    turn: state.turn + 1,
    restart: state.order[at] === state.order[state.at],
    picked,
  };
}

/** Switches to the occurrence at `at` in play order, unless it failed or already plays. */
export function pick(state: Playlist, at: number): Playlist {
  return at !== state.at && open(state, state.order[at]) ? playAt(state, at, true) : state;
}

/** The play `turn` reached its end: the same item again on repeat one, else the next. */
export function ended(state: Playlist, turn: number): Playlist {
  if (turn !== state.turn) return state;
  if (state.repeat === "one" && !stuck(state)) return playAt(state, state.at);
  const at = following(state, state.repeat === "list");
  return at === undefined ? state : playAt(state, at);
}

/**
 * The play `turn` could not start, and never plays again in this context. Moves on, even on
 * repeat, and stays when nothing else can play.
 */
export function skipped(state: Playlist, turn: number): Playlist {
  const index = state.order[state.at];
  if (turn !== state.turn || index === undefined) return state;
  const marked = { ...state, failed: [...state.failed.filter((one) => one !== index), index] };
  const at = following(marked, marked.repeat !== "off");
  return at === undefined ? marked : playAt(marked, at);
}

/** Off → list → one → off. */
export function cycled(state: Playlist): Playlist {
  const next = { off: "list", list: "one", one: "off" } as const;
  return { ...state, repeat: next[state.repeat] };
}

/** Shuffles all but the playing entry, which stays first, or restores the original order. */
export function shuffled(state: Playlist, random = Math.random): Playlist {
  const playing = state.order[state.at];
  if (state.shuffled) {
    return { ...state, order: state.base, at: state.base.indexOf(playing), shuffled: false };
  }
  const rest = state.order.filter((index) => index !== playing);
  for (let last = rest.length - 1; last > 0; last--) {
    const other = Math.floor(random() * (last + 1));
    [rest[last], rest[other]] = [rest[other], rest[last]];
  }
  return { ...state, order: [playing, ...rest], at: 0, shuffled: true };
}

/**
 * Follows the person's own list, which now holds `items`. An item it did not hold when Watch
 * opened waits for the next time. The playing occurrence stays even once it was taken out.
 */
export function arranged(state: Playlist, items: readonly ItemId[]): Playlist {
  const playing = state.order[state.at];
  const places = new Map(items.map((item, place) => [item, place]));
  const placeOf = (index: number) => places.get(state.entries[index]?.item ?? "");
  const base = state.entries.flatMap((_, index) => (placeOf(index) === undefined ? [] : [index]));
  if (state.own?.manual) base.sort((a, b) => (placeOf(a) ?? 0) - (placeOf(b) ?? 0));
  if (!base.includes(playing)) {
    const before = state.base.slice(0, state.base.indexOf(playing));
    const neighbor = before.findLast((index) => base.includes(index));
    base.splice(neighbor === undefined ? 0 : base.indexOf(neighbor) + 1, 0, playing);
  }
  const order = state.shuffled
    ? [...new Set([...state.order.filter((index) => base.includes(index)), ...base])]
    : base;
  if (same(base, state.base) && same(order, state.order)) return state;
  return { ...state, base, order, at: order.indexOf(playing) };
}

function same(a: number[], b: number[]) {
  return a.length === b.length && a.every((index, place) => index === b[place]);
}

/** The context Watch plays, from when a list opens it until Watch closes. Reads lag writes. */
let current: Playlist | undefined;
const [shown, setShown] = createSignal<Playlist>();
/** Turns only grow, so a new context never repeats a turn a closed one used. */
let lastTurn = 0;
/** The list a click is opening Watch from, until the route changes. */
/** `picked` where the person chose the entry, not only the list to play from its start or shuffled. */
let asked:
  | { context: () => Context; index: number; href: string; picked: boolean; shuffle?: boolean }
  | undefined;

export const playlist = shown;

function commit(next: Playlist | undefined) {
  if (next === current) return;
  current = next;
  if (next) lastTurn = Math.max(lastTurn, next.turn);
  setShown(next);
}

/** Changes the context, and moves the route to the occurrence it plays when that changed. */
function update(next: Playlist) {
  const before = current?.turn;
  commit(next);
  const after = playingEntry(next);
  if (!after || next.turn === before) return;
  const hash = playHref(after.play);
  // In place of the occurrence before, so Back leaves Watch.
  if (location.hash !== hash) location.replace(hash);
}

/** Opens Watch on the entry `index` of a list, which a click on its link is about to do. */
export function follow(context: () => Context, index: number) {
  asked = { context, index, href: location.hash, picked: true };
}

/** Opens Watch on the first entry of a list that can play, or on any one of them to shuffle. */
export function playList(list: Context, shuffle: boolean) {
  const playable = list.entries.flatMap(({ play }, index) => (play ? [{ play, index }] : []));
  const first = playable[shuffle ? Math.floor(Math.random() * playable.length) : 0];
  if (!first) return;
  asked = { context: () => list, index: first.index, href: location.hash, picked: false, shuffle };
  location.hash = playHref(first.play);
}

/**
 * The route moved to Watch playing `play`, or elsewhere with `undefined`. A list's click starts
 * its context. Watch playing the occurrence the context plays keeps it. Another video starts one
 * of its own.
 */
export function arrive(play: Play | undefined) {
  const opening = asked;
  asked = undefined;
  if (play && opening) {
    const context = opening.context();
    if (samePlay(context.entries[opening.index]?.play, play)) {
      const begun = begin(context, opening.index, lastTurn + 1);
      const found = begun && { ...begun, href: opening.href || undefined, picked: opening.picked };
      return commit(found && opening.shuffle ? shuffled(found) : found);
    }
  }
  if (play && current && samePlay(playingEntry(current)?.play, play)) return;
  commit(play && begin(videoContext(play), 0, lastTurn + 1));
}

function videoContext(play: Play): Context {
  return {
    kind: "video",
    name: "",
    entries: [{ play, item: play.item, title: "", channel: null }],
  };
}

export function switchTo(at: number) {
  if (current) update(pick(current, at));
}

/** The play `turn` reached its end. A play that is no longer under way changes nothing. */
export function finish(turn: number) {
  if (current?.turn === turn && listed(current)) update(ended(current, turn));
}

/**
 * Skips the play `turn`, which failed. Returns whether another occurrence plays now. A video on its
 * own keeps what still plays, such as its other files.
 */
export function skip(turn: number): boolean {
  if (current?.turn !== turn || !listed(current)) return false;
  update(skipped(current, turn));
  return current.turn !== turn;
}

/** Skips the play `turn` as `skip` does, but leaves it playing when nothing else can play. */
export function skipIfOther(turn: number): boolean {
  if (current?.turn !== turn || !listed(current)) return false;
  const next = skipped(current, turn);
  if (next.turn === turn) return false;
  update(next);
  return true;
}

/** The play `turn` has something new to play, so what stopped it no longer counts. */
export function recheck(turn: number) {
  if (current?.turn !== turn || !stuck(current)) return;
  const index = current.order[current.at];
  commit({ ...current, failed: current.failed.filter((one) => one !== index) });
}

/** The person's own list that plays now holds `items`. */
export function arrange(items: readonly ItemId[]) {
  if (current?.own) commit(arranged(current, items));
}

export function cycleRepeat() {
  if (current) commit(cycled(current));
}

export function toggleShuffle() {
  if (current) commit(shuffled(current));
}
