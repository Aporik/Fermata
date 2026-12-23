import type {
  ChatBadge,
  ChatColors,
  ChatMessage,
  ChatWindow,
  LiveChatPage,
} from "../../desktop/bindings";
import type { ChatLines, ChatSource, LiveChatSource } from "./source";

const chatLines: [string, ChatBadge | null, string][] = [
  ["창가자리", null, "안녕하세요!"],
  ["mokuren", null, "こんばんは！"],
  ["따뜻한우유", "member", "오늘도 기다렸어요"],
  ["달빛 작업실", "owner", "다들 어서 오세요. 소리 괜찮나요?"],
  ["느린걸음", null, "소리 딱 좋아요"],
  ["녹음실지기", "moderator", "신청곡은 게시글 댓글로 부탁드려요"],
  ["밤산책", null, "첫 곡부터 벌써 눈물이 나요😭 🎹✨"],
  ["tsukimi", null, "声がきれい"],
  ["komorebi", "member", "待ってました！ 今日のセトリ楽しみすぎる"],
  ["느린걸음", null, "ㅋㅋㅋ 저도요"],
  ["yoru", null, "最近寒いから のど大事にしてね"],
  ["haru_7", null, "新しいケーキの話もっと聞きたい"],
];
const chatMessages: ChatMessage[] = chatLines.map(([author, badge, text], line) => ({
  line,
  id: String(line),
  at: (line - chatLines.length) * 5000,
  author,
  badge,
  memberBadge: badge === "member" ? { id: "badge" } : null,
  runs: [{ kind: "text", text }],
  kind: { kind: "text" },
}));
const paid = (
  after: number,
  message: Pick<ChatMessage, "id" | "author" | "runs" | "kind">,
): ChatMessage => ({
  line: after,
  at: chatMessages[after].at,
  badge: null,
  memberBadge: null,
  ...message,
});
const colors = (background: string): ChatColors => ({
  background,
  text: "#000000",
  author: "#0000008a",
  amount: "#000000",
});
chatMessages.push(
  paid(8, {
    id: "membership",
    author: "minato",
    runs: [
      { kind: "text", text: "ずっと応援してます" },
      { kind: "emoji", name: ":_heart:", picture: { id: "heart" } },
    ],
    kind: { kind: "membership", headline: "Member for 6 months" },
  }),
  paid(10, {
    id: "superchat",
    author: "umi",
    runs: [{ kind: "text", text: "誕生日おめでとう！ これでおいしいもの食べてください" }],
    kind: { kind: "paid", amount: "¥1,000", colors: colors("#ffca28"), sticker: { id: "sticker" } },
  }),
  paid(3, {
    id: "paid",
    author: "종이배",
    runs: [{ kind: "text", text: "겨울마다 이 방송이 생각나요" }],
    kind: { kind: "paid", amount: "₩10,000", colors: colors("#1de9b6"), sticker: null },
  }),
);
chatMessages.sort((a, b) => a.line - b.line);
const chatWindow: ChatWindow = {
  index: 0,
  total: chatLines.length,
  from: 0,
  to: chatLines.length,
  first: chatMessages[0].at,
  last: chatMessages.at(-1)?.at ?? null,
  messages: chatMessages,
};

/** Bytes that stand in for one line of the file being collected. */
const LINE = 100;
/** Messages collected before the preview opened, and each batch since. */
const COLLECTED = 400;
const BATCH = 7;
const BATCH_MS = 10_000;

function liveMessage(index: number): ChatMessage {
  const message = chatMessages[index % chatMessages.length];
  // A batch covers the seconds since the one before.
  return { ...message, line: index * LINE, id: `live${index}`, at: index * (BATCH_MS / BATCH) };
}

/** The lines `from` up to but not including `to`. */
function livePage(from: number, to: number): LiveChatPage {
  const messages = Array.from({ length: to - from }, (_, index) => liveMessage(from + index));
  return { index: null, from: from * LINE, to: to * LINE, messages };
}

const picture = (fill: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="11" fill="${fill}"/></svg>`,
  )}`;
const pictures: Record<string, string> = {
  badge: picture("#0f9d58"),
  heart: picture("#e2557b"),
  sticker: picture("#6a5acd"),
};

/** Saved chat for the past stream alone, and chat that goes on for a recording. */
export function chatFixture(): ChatSource {
  const opened = Date.now();
  const collected = () => COLLECTED + Math.floor((Date.now() - opened) / BATCH_MS) * BATCH;
  const saved: ChatLines = {
    window: async () => chatWindow,
    lines: async () => ({ ...chatWindow, from: chatWindow.to, messages: [] }),
  };
  const live: LiveChatSource = {
    last: async (_, before, lines) => {
      const to = before === null ? collected() : before / LINE;
      return livePage(Math.max(to - lines, 0), to);
    },
    after: async (_, from, lines) =>
      livePage(from / LINE, Math.min(from / LINE + lines, collected())),
  };
  return {
    ...saved,
    // All of it lies before the start, where the preview stays.
    open: async (item) => (item === "5" ? { map: [] } : null),
    activity: async (_item, _map, _length, slices) =>
      Array.from({ length: slices }, (_, slice) => Math.round(20 * (1 + Math.sin(slice / 6)))),
    pictures: {
      kept: async () => ({
        channel: "",
        kept: Object.keys(pictures).map((id) => ({ id, file: id })),
      }),
      listen: () => () => undefined,
      url: (_channel, file) => pictures[file],
    },
    live,
    online: { open: async () => "replay", close: async () => undefined, replay: saved, live },
  };
}
