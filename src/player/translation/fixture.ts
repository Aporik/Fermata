import type {
  CaptionMode,
  CaptionSentence,
  ChatMode,
  TranslationEvent,
  TranslationState,
} from "../../desktop/bindings";
import type { TranscriptSource } from "../transcripts/source";
import type { TranslationSource } from "./source";

const korean: Record<string, string> = {
  "こんばんは みなさん聞こえてますか": "안녕하세요, 여러분 들리시나요?",
  "今日は雑談しながら ゆっくりやっていきます": "오늘은 잡담하면서 느긋하게 해 볼게요.",
  最近カフェで新しいケーキを食べました: "최근에 카페에서 새 케이크를 먹었어요.",
  "今日は配信の前に近所のカフェへ行ってきたので そこで食べた新しいケーキの話からゆっくり始めたいと思います。":
    "오늘은 방송 전에 근처 카페에 다녀와서, 거기서 먹은 새 케이크 이야기부터 천천히 시작하려고 해요.",
  "コメントもたくさんありがとうございます。": "댓글도 많이 남겨 주셔서 고마워요.",
};

const model = 1_348_432_160;
const states: Record<string, TranslationState> = {
  model: { state: "model", percent: 42, size: model },
  preparing: { state: "preparing" },
  download: { state: "stopped", reason: { kind: "download" } },
  start: { state: "stopped", reason: { kind: "start" } },
  memory: { state: "stopped", reason: { kind: "memory" } },
  gpu: { state: "stopped", reason: { kind: "gpu" } },
  key: { state: "stopped", reason: { kind: "api", problem: "key" } },
  unknown: { state: "stopped", reason: { kind: "api", problem: "model" } },
  unreachable: { state: "stopped", reason: { kind: "api", problem: "unreachable" } },
};

/** Answers a moment after it is asked, unless `state` names why it cannot. */
export function translationFixture(options: {
  transcripts: Pick<TranscriptSource, "captions">;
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
      const cues = await options.transcripts.captions(item, clock, alone);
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
      return { revision: `${item}-preview`, cues, sentences };
    },
    wantCaptions: async () => {},
  };
}
