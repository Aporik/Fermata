import { createEffect, createMemo, createSignal, untrack } from "solid-js";
import type {
  ChatMessage,
  ChatOpened,
  ChatWindow,
  ClockSpan,
  ItemId,
  KoreanMessage,
  VersionId,
} from "../../desktop/bindings";
import { ChatView } from "./chat-view";
import { broadcastMs, countUntil } from "./clock";
import { createFollow, type Reading } from "./follow";
import { createChatKorean } from "./korean";
import { AHEAD, BEFORE, KEEP, MOST_HELD, type ChatLines, type ChatSource } from "./source";

/** Reads on once the read lines end this close after the position. */
const SOON_MS = 20_000;
/** A step forward in the file larger than this, or back more than a second, is a seek. */
const SEEK_SECONDS = 5;
/** Waits this long after a failed read before reading on. */
const RETRY_MS = 5_000;

/** The lines read so far, `from` up to but not including `to`, and what they add. */
interface Held {
  /** The index the line numbers belong to. */
  index: number;
  total: number;
  from: number;
  to: number;
  /** Broadcast milliseconds of the first and last read lines. */
  first: number | null;
  last: number | null;
  messages: ChatMessage[];
}

/**
 * The item's chat, or `null` while it has none or none has opened yet. An item played online, with
 * no `version`, has none.
 */
export function createChat(
  of: () => { item: ItemId; version: VersionId | null; source: ChatSource },
) {
  const [chat, setChat] = createSignal<ChatOpened | null>(null);
  const [looked, setLooked] = createSignal(false);
  /** The version whose chat `take` already showed. */
  let taken: VersionId | undefined;
  createEffect(of, ({ item, version, source }) => {
    function answer(found: ChatOpened | null) {
      setChat(found);
      setLooked(true);
    }
    if (version === null) {
      answer(null);
      return;
    }
    if (version === taken) return;
    let current = true;
    source.open(item, version).then(
      (found) => {
        if (current) answer(found);
      },
      () => {
        if (current) answer(null);
      },
    );
    return () => {
      current = false;
    };
  });
  return {
    chat,
    /** The first look for a chat ended, also where there is none. */
    looked,
    close: () => setChat(null),
    /** Shows what was already opened for `version`, so its tab never leaves in between. */
    take(opened: ChatOpened | null, version: VersionId) {
      taken = version;
      setChat(opened);
    },
  };
}

/** What a chat shows at once in place of one that was followed while it was recorded. */
export interface ChatStart {
  /** Lines around where the person was. */
  window: ChatWindow;
  /** Of those lines, so that they do not show their originals first. */
  korean?: KoreanMessage[];
  /** Where they were reading back. */
  reading?: Reading;
}

/** Follows playback, jumps on a seek, and stops following while the person scrolls back. */
export function ChatTab(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  item: ItemId;
  map: ClockSpan[];
  position: number;
  source: ChatLines;
  start?: ChatStart;
  /** The chat turned out to hold nothing it can show. */
  onEmpty: () => void;
  /** The first read failed. Without this it is tried again. */
  onFail?: () => void;
}) {
  const now = createMemo(() => broadcastMs(props.map, props.position));
  /** Tells the translator what comes next once a second, not at every step of the position. */
  const second = createMemo(() => Math.floor(now() / 1000) * 1000);
  const [messages, setMessages] = createSignal(
    (): ChatMessage[] => props.start?.window.messages ?? [],
  );
  const [ready, setReady] = createSignal(() => props.start !== undefined);
  const shownCount = createMemo(() => countUntil(messages(), now()));
  const shown = createMemo(() => messages().slice(0, shownCount()));
  let held: Held | undefined = untrack(() => props.start?.window);
  const follow = createFollow({ onTop: () => older(props.item), onView: () => korean.look() });
  const korean = createChatKorean({
    follow,
    start: () => props.start?.korean,
    held: () => held && { item: props.item, ...held },
    shows: () => {
      const sight = follow.sight();
      if (!held || !sight) return undefined;
      const rows = shown().slice(sight.from, sight.to);
      const last = rows.at(-1);
      return {
        item: props.item,
        lines: {
          kind: "saved",
          index: held.index,
          // Before the first message only what comes next is wanted.
          from: rows[0]?.line ?? 0,
          to: last ? last.line + 1 : 0,
          at: second(),
        },
      };
    },
  });
  let heldItem: ItemId | undefined;
  // Each jump starts a generation, and answers to an older one are dropped.
  let generation = 0;
  let busy = false;
  let retryAt = 0;
  let previous: number | undefined;

  function hold(next: Held) {
    held = next;
    setMessages(next.messages);
    korean.prune(next);
  }

  /** Lines that show together with their Korean. */
  async function beside(item: ItemId, reading: Promise<ChatWindow>) {
    const lines = await reading;
    return korean.beside(item, lines.index, lines);
  }

  function fail(ask: number) {
    if (ask !== generation) return;
    busy = false;
    retryAt = Date.now() + RETRY_MS;
    if (!held) props.onFail?.();
  }

  function jump(item: ItemId, at: number) {
    const ask = ++generation;
    busy = true;
    const window = props.source.window(item, at, BEFORE, AHEAD);
    beside(item, window).then(
      (answer) => {
        if (ask !== generation) return;
        busy = false;
        if (answer.total === 0) {
          props.onEmpty();
          return;
        }
        hold(answer);
        setReady(true);
        follow.set(true);
      },
      () => fail(ask),
    );
  }

  function extend(item: ItemId, current: Held) {
    const ask = generation;
    busy = true;
    beside(item, props.source.lines(item, current.to, current.to + AHEAD)).then(
      (answer) => {
        if (ask !== generation) return;
        busy = false;
        // A jump or a trim replaced what this read continues.
        if (held !== current) return;
        if (answer.index !== current.index) {
          jump(item, now());
          return;
        }
        hold(
          trimmed({
            ...current,
            total: answer.total,
            to: answer.to,
            last: answer.last ?? current.last,
            messages: [...current.messages, ...answer.messages],
          }),
        );
      },
      () => fail(ask),
    );
  }

  function older(item: ItemId) {
    const current = held;
    if (!current || busy || current.from === 0 || current.messages.length >= MOST_HELD) return;
    const ask = generation;
    busy = true;
    const lines = props.source.lines(item, Math.max(current.from - BEFORE, 0), current.from);
    beside(item, lines).then(
      (answer) => {
        if (ask !== generation) return;
        busy = false;
        // A jump or a trim replaced what this read continues.
        if (held !== current) return;
        if (answer.index !== current.index) {
          jump(item, now());
          return;
        }
        follow.keep(() =>
          hold({
            ...current,
            total: answer.total,
            from: answer.from,
            first: answer.first ?? current.first,
            messages: [...answer.messages, ...current.messages],
          }),
        );
      },
      () => fail(ask),
    );
  }

  /** While following, drops all but the last `KEEP` messages before the position. */
  function trimmed(next: Held): Held {
    const cut = countUntil(next.messages, now()) - KEEP;
    if (!follow.follows() || cut <= 0) return next;
    const line = next.messages[cut].line;
    const messages = next.messages.filter((message) => message.line >= line);
    return { ...next, from: line, first: messages[0].at, messages };
  }

  /** `seconds` is the position that a seek moves, so a seek shows even across a cut. */
  function tick(item: ItemId, at: number, seconds: number, start: ChatStart | undefined) {
    if (item !== heldItem) {
      const first = heldItem === undefined ? start : undefined;
      heldItem = item;
      generation++;
      held = first?.window;
      busy = false;
      previous = undefined;
      if (first?.reading) follow.hold(first.reading);
      else if (!first) {
        setMessages([]);
        setReady(false);
      }
    }
    const seeked =
      previous !== undefined && (seconds < previous - 1 || seconds > previous + SEEK_SECONDS);
    previous = seconds;
    if (seeked) follow.set(true);
    const current = held;
    if (!current) {
      if ((!busy && Date.now() >= retryAt) || seeked) jump(item, at);
      return;
    }
    const outside =
      (current.from > 0 && at < (current.first ?? at)) ||
      // What follows closely is read on below.
      (current.to < current.total && at > (current.last ?? at) + (seeked ? 0 : SOON_MS));
    if (outside && (seeked || (follow.follows() && !busy && Date.now() >= retryAt))) {
      jump(item, at);
      return;
    }
    if (busy || Date.now() < retryAt || current.to >= current.total) return;
    if (!follow.follows() && current.messages.length >= MOST_HELD) return;
    if ((current.last ?? at) - at < SOON_MS) extend(item, current);
  }

  function showLatest() {
    follow.set(true);
    const current = held;
    if (current && current.to < current.total && now() > (current.last ?? now())) {
      jump(props.item, now());
    } else if (current) {
      hold(trimmed(current));
    }
  }

  createEffect(
    () => ({ item: props.item, at: now(), seconds: props.position, start: props.start }),
    ({ item, at, seconds, start }) => tick(item, at, seconds, start),
  );

  createEffect(
    () => second(),
    () => korean.look(),
  );

  return (
    <ChatView
      value={props.value}
      follow={follow}
      ready={ready()}
      messages={shown()}
      korean={korean.of}
      latest="현재 재생 위치로"
      onLatest={showLatest}
    />
  );
}
