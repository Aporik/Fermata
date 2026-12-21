import {
  createEffect,
  createMemo,
  createStore,
  onCleanup,
  snapshot,
  untrack,
  useContext,
} from "solid-js";
import type {
  ChatMessage,
  ChatRun,
  ItemId,
  KoreanMessage,
  WantedChat,
} from "../../desktop/bindings";
import { isKorean, TranslationContext } from "../translation/translation";
import type { Follow } from "./follow";

/** The longest that chat waits for Korean saved before, which takes a few milliseconds to read. */
const WAIT_MS = 200;
/** What the page shows is told once this long after it changed. */
const TELL_MS = 50;
/** Messages whose Korean is read at once after a Korean mode was chosen. */
const CHUNK = 500;

/** The chat that a tab holds. */
export interface HeldChat {
  item: ItemId;
  /** The index of a saved chat, or `null` while the chat is still recorded. */
  index: number | null;
  /** The line after the last one read. */
  to: number;
  messages: readonly ChatMessage[];
}

/** Lines of a chat, `from` up to but not including `to`. */
interface Lines {
  from: number;
  to: number;
}

const keyOf = ({ line, id }: Pick<ChatMessage, "line" | "id">) => `${line}/${id}`;

const byKey = (messages: readonly KoreanMessage[]) =>
  Object.fromEntries(messages.map((message) => [keyOf(message), message.runs]));

/** What `reading` finds soon enough to show at once with the chat it belongs to. */
export function soon(reading: Promise<KoreanMessage[]>): Promise<KoreanMessage[]> {
  return Promise.race([
    reading.catch(() => []),
    new Promise<KoreanMessage[]>((resolve) => setTimeout(resolve, WAIT_MS, [])),
  ]);
}

/**
 * Korean for the messages of one chat tab, from what was saved before and as it arrives. It tells
 * the translator what the tab shows, and nothing while the tab is hidden or shows originals only.
 */
export function createChatKorean(options: {
  follow: Follow;
  /** Korean of the chat that the tab begins with. */
  start?: () => readonly KoreanMessage[] | undefined;
  held: () => HeldChat | undefined;
  /** What the tab shows and what comes next. `undefined` while it is hidden or empty. */
  shows: () => WantedChat | undefined;
}) {
  const translation = useContext(TranslationContext);
  const on = createMemo(() => isKorean(translation.chatMode()));
  const [korean, setKorean] = createStore<Record<string, ChatRun[]>>(
    byKey(untrack(() => options.start?.()) ?? []),
  );
  /** The same as `on`, outside rendering. */
  let runs = false;
  /** Tells this tab's wish from those of other chats on the page. */
  const tab = {};
  /** What the translator was told last. */
  let told = "";
  let telling: ReturnType<typeof setTimeout> | undefined;
  /** Outside these lines nothing is kept. */
  let kept: Lines = { from: 0, to: Infinity };

  function add(messages: readonly KoreanMessage[]) {
    if (!runs || !messages.length) return;
    options.follow.keep(() =>
      setKorean((draft) => {
        Object.assign(draft, byKey(messages));
      }),
    );
  }

  /** Drops what lies outside `from` and `to`, which the tab reads again when it comes back. */
  function prune({ from, to }: Lines) {
    const grew = from === kept.from && to >= kept.to;
    kept = { from, to };
    if (grew) return;
    setKorean((draft) => {
      for (const key of Object.keys(draft)) {
        const line = Number.parseInt(key);
        if (line < from || line >= to) delete draft[key];
      }
    });
  }

  function read(item: ItemId, index: number | null, { from, to }: Lines) {
    return translation.source().chat(item, index, from, to);
  }

  /** Waits a moment for the saved Korean of `lines`, so that they show in it from the start. */
  async function beside<T extends Lines>(item: ItemId, index: number | null, lines: T): Promise<T> {
    if (runs && lines.from < lines.to) {
      const reading = read(item, index, lines).then(add);
      await Promise.race([
        reading.catch(() => undefined),
        new Promise((resolve) => setTimeout(resolve, WAIT_MS)),
      ]);
    }
    return lines;
  }

  /** Reads the saved Korean of everything held, the newest first. */
  async function readHeld() {
    const held = options.held();
    if (!held) return;
    const { item, index, messages } = held;
    let { to } = held;
    for (let end = messages.length; end > 0 && runs; end -= CHUNK) {
      const from = messages[Math.max(end - CHUNK, 0)].line;
      const found = await read(item, index, { from, to });
      const now = options.held();
      if (now?.item !== item || now.index !== index) return;
      add(found);
      to = from;
    }
  }

  function tell(wanted: WantedChat | null) {
    clearTimeout(telling);
    telling = undefined;
    const next = JSON.stringify(wanted);
    if (next === told) return;
    told = next;
    translation.wantChat(tab, wanted);
  }

  /** What the tab shows changed. */
  function look() {
    if (runs) telling ??= setTimeout(() => tell(options.shows() ?? null), TELL_MS);
  }

  createEffect(
    () => on(),
    (now) => {
      runs = now;
      if (!now) return;
      look();
      readHeld().catch(() => undefined);
      return () => {
        runs = false;
        tell(null);
        setKorean((draft) => {
          for (const key of Object.keys(draft)) delete draft[key];
        });
      };
    },
  );
  onCleanup(
    translation.listen((event) => {
      const held = options.held();
      if (event.kind === "chat" && held && event.index === held.index) add(event.messages);
    }),
  );

  return {
    /** What replaces the runs of `message`, once it is known. */
    of(this: void, message: ChatMessage): ChatRun[] | undefined {
      const runs = korean[keyOf(message)];
      // Runs are replaced whole, so rows need not follow what is in them.
      return runs && snapshot(runs);
    },
    beside,
    prune,
    look,
  };
}
