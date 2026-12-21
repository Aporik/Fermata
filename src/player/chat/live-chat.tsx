import { createSignal, onSettled } from "solid-js";
import type { ChatMessage, ItemId, LiveChatPage } from "../../desktop/bindings";
import { Empty } from "../../ui/components/empty";
import { ChatView } from "./chat-view";
import { createFollow, type Reading } from "./follow";
import { createChatKorean } from "./korean";
import { pace } from "./pace";
import { BEFORE, KEEP, MOST_HELD, type LiveChatSource } from "./source";

/** How often the collected chat is read on. */
const POLL_MS = 2_000;

/** Where the person is in chat that is still collected. */
export interface LiveSpot {
  /** Broadcast milliseconds of the newest message shown. */
  at: number | undefined;
  /** The message they scrolled back to and its broadcast milliseconds, unless they follow. */
  reading?: Reading & { at: number };
}

/**
 * Chat of a broadcast while Fermata records it or it plays online. It follows the newest message collected, since
 * how far YouTube's player lags behind the broadcast is unknown.
 */
export function LiveChatTab(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  item: ItemId;
  source: LiveChatSource;
  /** Hands out what tells where the person is, for the saved chat that takes over. */
  onSpot?: (spot: () => LiveSpot) => void;
}) {
  const [messages, setMessages] = createSignal<ChatMessage[]>([]);
  const [ready, setReady] = createSignal(false);
  const follow = createFollow({ onTop: () => void older(), onView: () => korean.look() });
  const korean = createChatKorean({
    follow,
    held: () => held && { item: props.item, index: held.index, to: held.to, messages: shown },
    shows: () => {
      const sight = follow.sight();
      const first = sight && shown[sight.from];
      const last = sight && shown[sight.to - 1];
      if (!held || !first || !last) return undefined;
      const later = ({ line }: ChatMessage) => line > last.line;
      const next = shown.slice(sight.to).find(later) ?? waiting.map((of) => of.message).find(later);
      const to = next?.line ?? held.to;
      // What waits for its turn shows only while the chat follows.
      const end = follow.follows() ? held.to : to;
      if (held.index !== null) {
        const { index } = held;
        return {
          item: props.item,
          lines: { kind: "saved", index, from: first.line, to, at: last.at },
        };
      }
      return { item: props.item, lines: { kind: "live", from: first.line, to, end } };
    },
  });
  /** The same as `messages`, outside rendering. */
  let shown: ChatMessage[] = [];
  /** Arrived and not shown yet, with when each shows. */
  let waiting: { message: ChatMessage; due: number }[] = [];
  /** The part of the file read so far, or nothing until chat arrives. */
  let held: Pick<LiveChatPage, "index" | "from" | "to"> | undefined;
  let arrivedAt = 0;
  let busy = false;
  let disposed = false;
  // Opening the tail again starts a generation, and reads of an older one are dropped.
  let generation = 0;
  let polling: ReturnType<typeof setTimeout> | undefined;
  let releasing: ReturnType<typeof setTimeout> | undefined;

  function show(next: ChatMessage[]) {
    // While following, only the last messages stay. Scrolling back reads older ones again.
    if (held && follow.follows() && next.length > KEEP) {
      next = next.slice(-KEEP);
      held.from = next[0].line;
    }
    shown = next;
    setMessages(next);
    if (held) korean.prune(held);
  }

  /** Shows what is due, or everything that waits. */
  function release(all = false) {
    clearTimeout(releasing);
    const now = performance.now();
    const next = waiting.findIndex(({ due }) => !all && due > now);
    const due = next < 0 ? waiting : waiting.slice(0, next);
    waiting = next < 0 ? [] : waiting.slice(next);
    if (due.length) show([...shown, ...due.map(({ message }) => message)]);
    if (waiting.length) releasing = setTimeout(release, waiting[0].due - now);
  }

  function arrive(found: ChatMessage[]) {
    release(true);
    const fresh = unseen(found, shown);
    if (!fresh.length) return;
    const now = performance.now();
    const delays = pace(
      fresh.map(({ at }) => at),
      now - arrivedAt,
    );
    arrivedAt = now;
    waiting = fresh.map((message, index) => ({ message, due: now + delays[index] }));
    release();
  }

  function replace(page: LiveChatPage) {
    waiting = [];
    held = { index: page.index, from: page.from, to: page.to };
    arrivedAt = performance.now();
    show(unseen(page.messages, []));
  }

  /** Lines that show together with their Korean. */
  async function beside(reading: Promise<LiveChatPage | null>) {
    const page = await reading;
    return page && korean.beside(props.item, page.index, page);
  }

  /** Reads what was collected since the last read, over several pages after a long while. */
  async function readOn(ask: number) {
    if (!held) {
      const page = await beside(props.source.last(props.item, null, BEFORE));
      if (disposed || ask !== generation) return;
      if (page) replace(page);
      setReady(true);
      return;
    }
    const found: ChatMessage[] = [];
    // The page never grows without end while the person reads back.
    while (follow.follows() || shown.length + found.length < MOST_HELD) {
      const { to } = held;
      // What the pages before a failed read brought still shows.
      const page = await beside(props.source.after(props.item, to, BEFORE)).catch(() => undefined);
      if (disposed || ask !== generation || !held) return;
      if (!page) break;
      if (page.from !== to) return replace(page);
      if (page.to === to) break;
      held.to = page.to;
      found.push(...page.messages);
    }
    if (found.length) arrive(found);
  }

  async function poll() {
    // While the Archive is away what was read stays, and the next read tries again.
    const ask = generation;
    await readOn(ask).catch(() => undefined);
    if (!disposed && ask === generation) polling = setTimeout(() => void poll(), POLL_MS);
  }

  async function older() {
    if (busy || !held || held.from === 0 || shown.length >= MOST_HELD) return;
    busy = true;
    try {
      let found: ChatMessage[] = [];
      while (held && held.from > 0 && !found.length) {
        const from: number = held.from;
        const page: LiveChatPage | null = await beside(props.source.last(props.item, from, BEFORE));
        // Following again dropped what this read continues.
        if (disposed || !page || held?.from !== from) return;
        held.from = page.from;
        found = page.messages;
      }
      follow.keep(() => show([...unseen(found, shown), ...shown]));
    } catch {
      // Scrolling on asks again.
    } finally {
      busy = false;
    }
  }

  function showLatest() {
    const behind = shown.length >= MOST_HELD;
    follow.set(true);
    if (!behind) return show(shown);
    generation++;
    held = undefined;
    waiting = [];
    clearTimeout(polling);
    clearTimeout(releasing);
    void poll();
  }

  onSettled(() => {
    props.onSpot?.(() => {
      const reading = follow.reading();
      const at = shown.find(({ id }) => id === reading?.id)?.at;
      return {
        // A reopened chat brings older messages after newer ones.
        at: shown.length ? Math.max(...shown.slice(-KEEP).map((message) => message.at)) : undefined,
        reading: reading && at !== undefined ? { ...reading, at } : undefined,
      };
    });
    void poll();
    return () => {
      disposed = true;
      clearTimeout(polling);
      clearTimeout(releasing);
    };
  });

  return (
    <ChatView
      value={props.value}
      follow={follow}
      ready={ready()}
      messages={messages()}
      korean={korean.of}
      empty={
        <Empty icon="talk" title="아직 채팅이 없어요">
          채팅이 올라오면 여기에 보여요.
        </Empty>
      }
      latest="최신 채팅으로"
      onLatest={showLatest}
    />
  );
}

/** Drops repeats from `found`, since a write that failed halfway is repeated whole. */
function unseen(found: ChatMessage[], shown: ChatMessage[]) {
  const known = new Set(shown.map(({ id }) => id));
  return found.filter(({ id }) => !known.has(id) && known.add(id));
}
