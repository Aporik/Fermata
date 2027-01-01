import type {
  CaptionMode,
  CaptionSentence,
  ChatMessage,
  ChatRun,
  KoreanMessage,
  ChatMode,
  TranslationEvent,
  TranslationState,
} from "../../desktop/bindings";
import type { ChatSource } from "../chat/source";
import type { PlayerSource } from "../source";
import type { TranslationSource } from "./source";

const korean: Record<string, string> = {
  "こんばんは みなさん聞こえてますか": "안녕하세요, 여러분 들리시나요?",
  "今日は雑談しながら ゆっくりやっていきます": "오늘은 잡담하면서 느긋하게 해 볼게요.",
  最近カフェで新しいケーキを食べました: "최근에 카페에서 새 케이크를 먹었어요.",
  "今日は配信の前に近所のカフェへ行ってきたので そこで食べた新しいケーキの話からゆっくり始めたいと思います。":
    "오늘은 방송 전에 근처 카페에 다녀와서, 거기서 먹은 새 케이크 이야기부터 천천히 시작하려고 해요.",
  "コメントもたくさんありがとうございます。": "댓글도 많이 남겨 주셔서 고마워요.",
  "はい、それでは練習を始めますね。": "네, 그럼 연습을 시작할게요.",
  "まずはゆっくり指を温めましょう。": "우선 천천히 손가락을 풀어 볼까요.",
};

const chatKorean: Record<string, string> = {
  "こんばんは！": "안녕!",
  声がきれい: "목소리 예쁘다",
  "待ってました！ 今日のセトリ楽しみすぎる": "기다렸어! 오늘 셋리스트 너무 기대돼",
  "最近寒いから のど大事にしてね": "요즘 추우니까 목 관리 잘해",
  新しいケーキの話もっと聞きたい: "새 케이크 얘기 더 듣고 싶어",
  ずっと応援してます: "계속 응원할게",
  "誕生日おめでとう！ これでおいしいもの食べてください": "생일 축하해! 이걸로 맛있는 거 먹어",
};

function chatOf({ line, id, runs }: ChatMessage): KoreanMessage | undefined {
  const translated = runs.map((run): ChatRun =>
    run.kind === "text" ? { kind: "text", text: chatKorean[run.text] ?? run.text } : run,
  );
  const known = runs.some((run) => run.kind === "text" && run.text in chatKorean);
  return known ? { line, id, runs: translated } : undefined;
}

const model = 1_348_432_160;
const states: Record<string, TranslationState> = {
  model: { state: "model", percent: 42, size: model },
  preparing: { state: "preparing" },
  download: { state: "stopped", reason: { kind: "download" } },
  removed: { state: "stopped", reason: { kind: "removed" } },
  start: { state: "stopped", reason: { kind: "start" } },
  memory: { state: "stopped", reason: { kind: "memory" } },
  gpu: { state: "stopped", reason: { kind: "gpu" } },
  key: { state: "stopped", reason: { kind: "api", problem: "key" } },
  unknown: { state: "stopped", reason: { kind: "api", problem: "model" } },
  unreachable: { state: "stopped", reason: { kind: "api", problem: "unreachable" } },
};

/** Answers a moment after it is asked, unless `state` names why it cannot. */
export function translationFixture(options: {
  cues: PlayerSource["captions"];
  messages: Pick<ChatSource, "window" | "live">;
  state: string | null;
  captions: string | null;
  chat: string | null;
}): TranslationSource {
  const modes = {
    captions: (options.captions ?? "off") as CaptionMode,
    chat: (options.chat ?? "original") as ChatMode,
  };
  let state = states[options.state ?? ""] ?? { state: "ready" };
  const works = () => state.state === "ready";
  /** Messages answered before, which later reads find. */
  const saved = new Set<string>();
  let queue: ReturnType<typeof setTimeout>[] = [];
  async function messagesOf(item: string, index: number | null, from: number, to: number) {
    const page =
      index === null
        ? await options.messages.live.after(item, from, Infinity)
        : await options.messages.window(item, 0, 0, 0);
    return (page?.messages ?? []).filter(({ line }) => line >= from && line < to);
  }
  let emit: (event: TranslationEvent) => void = () => {};
  return {
    modes: async () => modes,
    setCaptionMode: async () => {},
    setChatMode: async () => {},
    subscribe: async (listener) => {
      emit = listener;
      emit({ kind: "state", state });
    },
    prepare: async () => state.state !== "model",
    retry: async () => {
      state = { state: "preparing" };
      emit({ kind: "state", state });
      setTimeout(() => {
        state = { state: "ready" };
        emit({ kind: "state", state });
      }, 1500);
    },
    captions: async (item, clock, alone) => {
      const cues = await options.cues(item, clock, alone);
      const sentences: CaptionSentence[] = [];
      for (let from = 0; from < cues.length;) {
        const pair = cues.slice(from, from + 2);
        // Two rows that the table translates as one.
        const joined = pair.map(({ text }) => text).join(" ");
        const rows = pair.length === 2 && joined in korean ? pair : pair.slice(0, 1);
        const text = rows.map((row) => row.text).join(" ");
        sentences.push({
          from,
          to: from + rows.length,
          start: rows[0].start,
          end: rows[rows.length - 1].end,
          korean: works() ? (korean[text] ?? null) : null,
        });
        from += rows.length;
      }
      return { revision: `${item}-${cues.length}`, cues, sentences };
    },
    wantCaptions: async () => {},
    chat: async (item, index, from, to) => {
      if (!works()) return [];
      const messages = await messagesOf(item, index, from, to);
      return messages.filter(({ id }) => saved.has(id)).flatMap((message) => chatOf(message) ?? []);
    },
    wantChat: async (wanted) => {
      for (const timer of queue) clearTimeout(timer);
      queue = [];
      if (!wanted || !works()) return;
      const { lines } = wanted;
      const index = lines.kind === "saved" ? lines.index : null;
      const messages = await messagesOf(wanted.item, index, lines.from, lines.to);
      const missing = messages.filter(({ id }) => !saved.has(id)).reverse();
      queue = missing.map((message, order) =>
        setTimeout(() => {
          saved.add(message.id);
          const answer = chatOf(message);
          if (answer) emit({ kind: "chat", index, messages: [answer] });
        }, order * 60),
      );
    },
  };
}
