import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, createSignal, flush, For, Repeat, Show } from "solid-js";
import type {
  ChatBadge,
  ChatMessage,
  ChatOpened,
  ChatRun,
  ChatWindow,
  ClockSpan,
  ItemId,
  VersionId,
} from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { broadcastMs, countUntil } from "./clock";
import type { ChatSource } from "./source";
import styles from "./chat.module.css";

/** Lines read before the position on a jump, and after the last read line on each read. */
const BEFORE = 150;
const AHEAD = 300;
/** Messages kept above the position while chat follows playback. */
const KEEP = 300;
/** Most messages held while the person reads back, so the page never grows without end. */
const MOST_HELD = 3_000;
/** Reads on once the read lines end this close after the position. */
const SOON_MS = 20_000;
/** A step forward in the file larger than this, or back more than a second, is a seek. */
const SEEK_SECONDS = 5;
/** Reads older lines once the person scrolls this close to the top. */
const TOP_PX = 400;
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

/** Where playback is: seconds into the version's file, or already on the broadcast clock. */
export type ChatClock = { kind: "file"; seconds: number } | { kind: "broadcast"; seconds: number };

/** Puts the item's chat beside `children`, the player, when the item has chat. */
export function ChatBeside(props: {
  item: ItemId;
  version: VersionId;
  clock: ChatClock;
  source: ChatSource;
  children: JSX.Element;
}) {
  const [chat, setChat] = createSignal<ChatOpened | null>(null);
  createEffect(
    () => ({ item: props.item, version: props.version, source: props.source }),
    ({ item, version, source }) => {
      let current = true;
      source.open(item, version).then(
        (found) => {
          if (current) setChat(found);
        },
        () => {
          if (current) setChat(null);
        },
      );
      return () => {
        current = false;
      };
    },
  );
  return (
    <div class={styles.beside}>
      {props.children}
      <Show when={chat()}>
        {(found) => (
          <ChatPanel
            item={props.item}
            map={props.clock.kind === "file" ? found().map : []}
            position={props.clock.seconds}
            source={props.source}
            onEmpty={() => setChat(null)}
          />
        )}
      </Show>
    </div>
  );
}

/** Follows playback, jumps on a seek, and stops following while the person scrolls back. */
function ChatPanel(props: {
  item: ItemId;
  /** Empty when `position` is already on the broadcast clock. */
  map: ClockSpan[];
  /** Seconds where playback is, the same clock as a seek moves. */
  position: number;
  source: ChatSource;
  /** The chat turned out to hold nothing it can show. */
  onEmpty: () => void;
}) {
  const now = createMemo(() => broadcastMs(props.map, props.position));
  const [messages, setMessages] = createSignal<ChatMessage[]>([]);
  const [ready, setReady] = createSignal(false);
  const [following, setFollowing] = createSignal(true);
  // The same, for the reads and writes outside rendering.
  let follows = true;
  const shownCount = createMemo(() => countUntil(messages(), now()));
  const shown = createMemo(() => messages().slice(0, shownCount()));
  let scroller: HTMLElement | undefined;
  let held: Held | undefined;
  let heldItem: ItemId | undefined;
  // Each jump starts a generation, and answers to an older one are dropped.
  let generation = 0;
  let busy = false;
  let retryAt = 0;
  let previous: number | undefined;

  function follow(value: boolean) {
    follows = value;
    setFollowing(value);
  }

  function hold(next: Held) {
    held = next;
    setMessages(next.messages);
  }

  function fail(ask: number) {
    if (ask !== generation) return;
    busy = false;
    retryAt = Date.now() + RETRY_MS;
    if (!held) props.onEmpty();
  }

  function jump(item: ItemId, at: number) {
    const ask = ++generation;
    busy = true;
    props.source.window(item, at, BEFORE, AHEAD).then(
      (answer) => {
        if (ask !== generation) return;
        busy = false;
        if (answer.total === 0) {
          props.onEmpty();
          return;
        }
        hold(answer);
        setReady(true);
        follow(true);
      },
      () => fail(ask),
    );
  }

  function extend(item: ItemId, current: Held) {
    const ask = generation;
    busy = true;
    props.source.lines(item, current.to, current.to + AHEAD).then(
      (answer: ChatWindow) => {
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
    props.source.lines(item, Math.max(current.from - BEFORE, 0), current.from).then(
      (answer) => {
        if (ask !== generation) return;
        busy = false;
        // A jump or a trim replaced what this read continues.
        if (held !== current) return;
        if (answer.index !== current.index) {
          jump(item, now());
          return;
        }
        const height = scroller?.scrollHeight ?? 0;
        hold({
          ...current,
          total: answer.total,
          from: answer.from,
          first: answer.first ?? current.first,
          messages: [...answer.messages, ...current.messages],
        });
        // Keeps what the person reads in place as older messages come in above it.
        flush();
        if (scroller) scroller.scrollTop += scroller.scrollHeight - height;
      },
      () => fail(ask),
    );
  }

  /** While following, drops all but the last `KEEP` messages before the position. */
  function trimmed(next: Held): Held {
    const cut = countUntil(next.messages, now()) - KEEP;
    if (!follows || cut <= 0) return next;
    const line = next.messages[cut].line;
    const messages = next.messages.filter((message) => message.line >= line);
    return { ...next, from: line, first: messages[0].at, messages };
  }

  /** `seconds` is the position that a seek moves, which shows a seek even across a cut. */
  function tick(item: ItemId, at: number, seconds: number) {
    if (item !== heldItem) {
      heldItem = item;
      generation++;
      held = undefined;
      busy = false;
      previous = undefined;
      setMessages([]);
      setReady(false);
    }
    const seeked =
      previous !== undefined && (seconds < previous - 1 || seconds > previous + SEEK_SECONDS);
    previous = seconds;
    if (seeked) follow(true);
    const current = held;
    if (!current) {
      if (!busy || seeked) jump(item, at);
      return;
    }
    const outside =
      (current.from > 0 && at < (current.first ?? at)) ||
      (current.to < current.total && at > (current.last ?? at));
    if (outside && (seeked || (follows && !busy && Date.now() >= retryAt))) {
      jump(item, at);
      return;
    }
    if (busy || Date.now() < retryAt || current.to >= current.total) return;
    if (!follows && current.messages.length >= MOST_HELD) return;
    if ((current.last ?? at) - at < SOON_MS) extend(item, current);
  }

  function showLatest() {
    follow(true);
    const current = held;
    if (current && current.to < current.total && now() > (current.last ?? now())) {
      jump(props.item, now());
    } else if (current) {
      hold(trimmed(current));
    }
  }

  function look() {
    if (!scroller) return;
    const atEnd = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 24;
    if (atEnd !== follows) follow(atEnd);
    if (!atEnd && scroller.scrollTop < TOP_PX) older(props.item);
  }

  createEffect(
    () => ({ item: props.item, at: now(), seconds: props.position }),
    ({ item, at, seconds }) => tick(item, at, seconds),
  );
  createEffect(
    () => ({ on: following(), list: shown() }),
    ({ on }) => {
      if (on && scroller) scroller.scrollTop = scroller.scrollHeight;
    },
  );

  return (
    <aside class={styles.panel} aria-label="채팅">
      <div ref={(element) => (scroller = element)} class={styles.scroll} onScroll={look}>
        <Show
          when={ready()}
          fallback={
            <div class={styles.skeletons} role="status" aria-label="채팅 불러오는 중">
              <Repeat count={8}>{() => <span />}</Repeat>
            </div>
          }
        >
          <ul class={styles.chat}>
            <For each={shown()} keyed={(message) => `${message.line}/${message.id}`}>
              {(message) => <Message message={message()} />}
            </For>
          </ul>
        </Show>
      </div>
      <Show when={!following()}>
        <div class={styles.back}>
          <Button variant="glass" size="sm" icon="arrowDown" onClick={showLatest}>
            현재 재생 위치로
          </Button>
        </div>
      </Show>
    </aside>
  );
}

function Message(props: { message: ChatMessage }) {
  const kind = () => props.message.kind;
  return (
    <Show
      when={kind().kind !== "text"}
      fallback={
        <li>
          <Author name={props.message.author} badge={props.message.badge} />
          <Runs runs={props.message.runs} />
        </li>
      }
    >
      <li class={styles.card} data-kind={kind().kind}>
        <p class={styles.headline}>
          {props.message.author}
          <Show when={amount(kind())}>{(paid) => <span>{paid()}</span>}</Show>
        </p>
        <Show when={headline(kind())}>{(text) => <p class={styles.note}>{text()}</p>}</Show>
        <Show when={props.message.runs.length > 0}>
          <p>
            <Runs runs={props.message.runs} />
          </p>
        </Show>
      </li>
    </Show>
  );
}

function amount(kind: ChatMessage["kind"]) {
  return kind.kind === "paid" ? kind.amount : undefined;
}

function headline(kind: ChatMessage["kind"]) {
  return kind.kind === "membership" ? kind.headline : undefined;
}

function Author(props: { name: string; badge: ChatBadge | null }) {
  return (
    <span
      class={styles.author}
      data-role={props.badge ?? undefined}
      data-tone={
        props.badge === "moderator" ? "info" : props.badge === "member" ? "success" : undefined
      }
    >
      {props.name}
      <Show when={props.badge === "moderator"}>
        <span role="img" aria-label="관리자">
          <Icon name="moderator" size={13} />
        </span>
      </Show>
      <Show when={props.badge === "member"}>
        <span role="img" aria-label="회원">
          <Icon name="members" size={13} />
        </span>
      </Show>
    </span>
  );
}

function Runs(props: { runs: ChatRun[] }) {
  return (
    <For each={props.runs}>
      {(run) => (run.kind === "text" ? run.text : <span class={styles.emoji}>{run.name}</span>)}
    </For>
  );
}
