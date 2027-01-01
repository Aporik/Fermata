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
