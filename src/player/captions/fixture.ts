import type { RecognitionEvent, RecognitionState, WantedRecognition } from "../../desktop/bindings";
import type { PlayerSource } from "../source";

type Cues = [start: number, end: number, text: string][];

const captions: Cues = [
  [0, 4, "こんばんは みなさん聞こえてますか"],
  [4.6, 10, "今日は雑談しながら ゆっくりやっていきます"],
  [10.4, 15, "最近カフェで新しいケーキを食べました"],
];

/** Where the past stream begins, with one sentence over two rows. */
const opening: Cues = [
  [751, 755, "こんばんは みなさん聞こえてますか"],
  [756, 762, "今日は配信の前に近所のカフェへ行ってきたので"],
  [763, 769, "そこで食べた新しいケーキの話からゆっくり始めたいと思います。"],
  [770, 775, "コメントもたくさんありがとうございます。"],
];

/** Captions of the items `0` and `5`, and none of the others. */
export const captionsFixture: PlayerSource["captions"] = async (item, _clock, alone) => {
  const cues = alone ? [] : item === "0" ? captions : item === "5" ? opening : [];
  return cues.map(([start, end, text]) => ({ start, end, text }));
};

/** Said in turn in the two sentences of each part. */
const said = ["はい、それでは練習を始めますね。", "まずはゆっくり指を温めましょう。"];
const PARTS = 12;
const PART_SECONDS = 26;

interface Scene {
  asked?: boolean;
  /** Parts that are done. */
  made?: number;
  /** Nobody speaks. */
  silent?: boolean;
  /** Where the work stands until a button is pressed. */
  held?: RecognitionState;
}

/** Each way the captions of the item `1` can stand. A press goes on from there. */
const scenes: Record<string, Scene> = {
  offer: {},
  stopped: { made: 4 },
  preparing: { asked: true, held: { state: "preparing" } },
  working: { asked: true, made: 4, held: { state: "working", percent: 34 } },
  "failed-start": { asked: true, held: { state: "failed", reason: "start" } },
  "failed-sound": { asked: true, made: 4, held: { state: "failed", reason: "sound" } },
  "failed-save": { asked: true, made: 4, held: { state: "failed", reason: "save" } },
  passed: { asked: true, made: 11, held: { state: "idle" } },
  done: { asked: true, made: PARTS },
  silent: { asked: true, made: PARTS, silent: true },
};

/** When YouTube is asked for its captions again. */
const asks: Record<string, () => Date> = {
  soon: () => new Date(Date.now() + 5000),
  today: () => evening(0),
  tomorrow: () => evening(1),
};

function evening(days: number) {
  const at = new Date();
  at.setDate(at.getDate() + days);
  at.setHours(18, 0, 0, 0);
  return at;
}

/** Without a `scene` nothing can be made, as for an item that has captions. */
export function recognitionFixture(
  scene: string | null,
  /** A name of `asks`. */
  ask: string | null = null,
): Pick<PlayerSource, "captions" | "recognition"> {
  const start = scenes[scene ?? ""];
  let { asked = false, made = 0, held } = start ?? {};
  let wanted: WantedRecognition | null = null;
  let state: RecognitionState = { state: "idle" };
  let timer: ReturnType<typeof setTimeout> | undefined;
  let emit: (event: RecognitionEvent) => void = () => {};
  function tell(next: RecognitionState) {
    state = next;
    // Later than the call that caused it, as from the app.
    setTimeout(() =>
      emit({ kind: "state", item: next.state === "idle" ? null : "1", state: next }),
    );
  }
  const percent = () => Math.floor((made / PARTS) * 100);
  function step() {
    made += 1;
    emit({ kind: "rows", item: "1" });
    if (made === PARTS) return tell({ state: "idle" });
    tell({ state: "working", percent: percent() });
    timer = setTimeout(step, 1100);
  }
  function work() {
    clearTimeout(timer);
    if (wanted?.item !== "1" || !asked || made === PARTS) {
      if (state.state !== "idle") tell({ state: "idle" });
      return;
    }
    tell({ state: "preparing" });
    if (held) return tell(held);
    timer = setTimeout(step, 1500);
  }
  const planned = asks[ask ?? ""]?.();
  const askAt = () => (planned && planned.getTime() > Date.now() ? planned.toISOString() : null);
  return {
    captions: async (item, clock, alone) => {
      if (item !== "1" || !start) return captionsFixture(item, clock, alone);
      const cues = start.silent ? 0 : made * said.length;
      return Array.from({ length: cues }, (_, index) => {
        const at = (index * PART_SECONDS) / said.length;
        return { start: at, end: at + 6, text: said[index % said.length] };
      });
    },
    recognition: {
      read: async (item) =>
        item === "1" && start
          ? {
              rows: made > 0 && !start.silent,
              offer: { asked, percent: percent(), askAt: askAt() },
            }
          : { rows: false, offer: null },
      ask: async () => {
        asked = true;
        held = undefined;
        work();
      },
      stop: async () => {
        asked = false;
        work();
      },
      want: async (next) => {
        const goesOn = wanted?.item === next?.item;
        wanted = next;
        if (!goesOn) work();
      },
      subscribe: async (listener) => {
        emit = listener;
        tell(state);
      },
    },
  };
}
