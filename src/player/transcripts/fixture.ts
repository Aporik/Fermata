import type {
  ItemId,
  SummarySentence,
  SummaryView,
  TalkSegment,
  TranscriptOption,
} from "../../desktop/bindings";
import type { Edit, Row, TranscriptSource, View } from "./source";

/** Made-up lines a chat stream repeats between songs. */
const lines = [
  "こんばんは、みなさん聞こえてますか？",
  "今日は雑談しながらゆっくりやっていきます。",
  "最近カフェで新しいケーキを食べたんですよ。",
  "チーズケーキがすごく美味しくて、また行きたいです。",
  "コメントありがとうございます。",
  "次は来週の予定についてお話しします。",
  "金曜日の夜にまた配信する予定です。",
  "コメントでケーキのおすすめを教えてください。",
  "それじゃあ次の曲いってみようかな。",
  "またね",
];

/** Stretches of talk between the preview setlist's songs, on the item's clock. */
const talk: [start: number, end: number][] = [
  [0, 128],
  [372, 583],
  [827, 1048],
  [1292, 1898],
  [2142, 2400],
];

/** Singing the run left out, under the preview setlist's songs. */
const skipped: [start: number, end: number][] = [
  [130, 370],
  [585, 825],
  [1050, 1290],
  [1900, 2140],
];

/** Rows every few seconds through each stretch, with a 75-second monologue near the end. */
const speech: [start: number, end: number, text: string][] = talk.flatMap(([from, to], part) => {
  const rows: [number, number, string][] = [];
  let at = from;
  let index = part * 3;
  while (at + 4 < to) {
    if (part === 4 && rows.length === 4) {
      rows.push([at, at + 75, "ここからはひとりでずっと昔の思い出を話していきますね。"]);
      at += 77;
      continue;
    }
    const length = 4 + ((index * 7) % 5);
    rows.push([at, Math.min(at + length, to), lines[index % lines.length] ?? ""]);
    at += length + 3 + (index % 4);
    index += 1;
  }
  return rows;
});

const captions: [start: number, end: number, text: string][] = [
  [0, 4, "こんばんは みなさん聞こえてますか"],
  [4.6, 10, "今日は雑談しながら ゆっくりやっていきます"],
  [10.4, 15, "最近カフェで新しいケーキを食べました"],
];

/** Where the past stream begins, with one sentence over two rows. */
const opening: [start: number, end: number, text: string][] = [
  [751, 755, "こんばんは みなさん聞こえてますか"],
  [756, 762, "今日は配信の前に近所のカフェへ行ってきたので"],
  [763, 769, "そこで食べた新しいケーキの話からゆっくり始めたいと思います。"],
  [770, 775, "コメントもたくさんありがとうございます。"],
];

const sources: TranscriptOption[] = [
  { key: "generated", kind: "generated", language: null },
  { key: "subtitles.ja.srv3", kind: "subtitles", language: "ja" },
  { key: "automatic_captions.ja.srv3", kind: "automatic", language: "ja" },
];

interface State {
  revision: number;
  chosen: string | null;
  /** By key, the person's text for a generated row: empty hides it. */
  edits: Map<string, string>;
  added: { id: string; start: number; end: number; text: string }[];
}

const time = (seconds: number, placed = true) => ({ seconds, at: placed ? seconds : null });

function generatedRows(state: State, hidden: boolean): Row[] {
  const rows: Row[] = [];
  speech.forEach(([start, end, text], index) => {
    const key = `g${index}`;
    const edit = state.edits.get(key);
    const target = { kind: "generated", start, end, version: null } as const;
    if (edit === undefined)
      rows.push({
        key,
        kind: "generated",
        start: time(start),
        end: time(end),
        text,
        target,
        edit: null,
      });
    else if (edit === "") {
      if (hidden)
        rows.push({
          key: `h${index}`,
          kind: "hidden",
          start: time(start),
          end: time(end),
          text,
          target: null,
          edit: key,
        });
    } else
      rows.push({
        key: `e${key}`,
        kind: "edited",
        start: time(start),
        end: time(end),
        text: edit,
        target: { kind: "edited", id: key },
        edit: key,
      });
  });
  skipped.forEach(([start, end], index) =>
    rows.push({
      key: `s${index}`,
      kind: "skipped",
      start: time(start),
      end: time(end),
      text: "",
      target: null,
      edit: null,
    }),
  );
  for (const added of state.added)
    rows.push({
      key: `e${added.id}`,
      kind: "added",
      start: time(added.start),
      end: time(added.end),
      text: added.text,
      target: { kind: "edited", id: added.id },
      edit: added.id,
    });
  // A row of a version that no map places.
  rows.push({
    key: "g-unplaced",
    kind: "generated",
    start: time(12, false),
    end: time(15, false),
    text: "別の録画にだけある部分です。",
    target: null,
    edit: null,
  });
  return rows.sort((a, b) => (a.start.at ?? Infinity) - (b.start.at ?? Infinity));
}

/** A transcript in memory: item `0` with a run and captions, item `1` with nothing yet. */
export function transcriptFixture(): TranscriptSource & {
  summary(item: ItemId): Promise<SummaryView>;
} {
  const states = new Map<ItemId, State>();
  const state = (item: ItemId) => {
    let found = states.get(item);
    if (!found) {
      found = { revision: 0, chosen: null, edits: new Map(), added: [] };
      states.set(item, found);
    }
    return found;
  };

  function view(item: ItemId, shown: string | null, online: boolean): View {
    const found = state(item);
    if (item !== "0" && item !== "5")
      return { revision: 0, sources: [], shown: null, generated: false, rows: [] };
    const listed = online ? sources.slice(1) : sources;
    const key =
      listed.find((source) => source.key === shown)?.key ??
      listed.find((source) => source.key === found.chosen)?.key ??
      listed[0]?.key ??
      null;
    const rows: Row[] =
      key === "generated"
        ? generatedRows(found, true)
        : captions.map(([start, end, text], index) => ({
            key: `c${index}`,
            kind: "caption",
            start: time(start),
            end: time(end),
            text,
            target: null,
            edit: null,
          }));
    return { revision: found.revision, sources: listed, shown: key, generated: true, rows };
  }

  /** `false` when the row the edit names is gone. */
  function apply(item: ItemId, edit: Edit) {
    const found = state(item);
    switch (edit.kind) {
      case "choose":
        found.chosen = edit.source;
        break;
      case "restore":
        found.edits.delete(edit.id);
        found.added = found.added.filter((added) => added.id !== edit.id);
        break;
      case "add": {
        const next = generatedRows(found, false)
          .map((row) => row.start.at ?? Infinity)
          .filter((start) => start > (edit.at ?? 0) + 0.001);
        const end = Math.min((edit.at ?? 0) + 10, ...next);
        found.added.push({
          id: crypto.randomUUID(),
          start: edit.at ?? 0,
          end,
          text: edit.text.trim(),
        });
        break;
      }
      case "text": {
        const target = edit.target;
        if (target.kind === "generated") {
          const index = speech.findIndex(([start]) => start === target.start);
          if (index < 0) return false;
          found.edits.set(`g${index}`, edit.text.trim());
        } else if (found.edits.has(target.id)) found.edits.set(target.id, edit.text.trim());
        else {
          const added = found.added.find((row) => row.id === target.id);
          if (!added) return false;
          if (edit.text.trim()) added.text = edit.text.trim();
          else found.added = found.added.filter((row) => row !== added);
        }
        break;
      }
    }
    found.revision += 1;
    return true;
  }

  /** One sentence citing rows `from` to `to` of `speech`, or nowhere to play with `lost`. */
  function sentence(text: string, from: number, to: number, lost = false): SummarySentence {
    const rows = speech.slice(from, to + 1).map(([start, , line]) => ({ start, text: line }));
    const start = rows[0]?.start ?? 0;
    return { text, rows, seek: lost ? null : { version: null, start } };
  }

  /** The windows a run would read: each stretch, cut about every four minutes. */
  function windows(): TalkSegment[] {
    const found: TalkSegment[] = [];
    for (const [from, to] of talk) {
      const rows = speech.filter(([start, end]) => start >= from && end <= to && end - start <= 60);
      let first = 0;
      while (first < rows.length) {
        const start = rows[first]?.[0] ?? 0;
        let last = first;
        while (last + 1 < rows.length && (rows[last + 1]?.[0] ?? 0) - start < 240) last += 1;
        found.push({
          id: found.length + 1,
          start,
          end: rows[last]?.[1] ?? start,
          heading: null,
          sentences: [],
        });
        first = last + 1;
      }
    }
    return found;
  }

  const headings = [
    "인사와 근황",
    "카페에서 먹은 케이크",
    "다음 방송 일정",
    "시청자에게 받은 추천",
    "다시 인사",
  ];

  function summary(): Pick<SummaryView, "overview" | "segments"> {
    const segments = windows().map((window, index) => {
      const first = speech.findIndex(([start]) => start >= (window.start ?? 0));
      const last = speech.findLastIndex(([, end]) => end <= (window.end ?? 0));
      const heading = headings[index % headings.length] ?? "";
      const sentences = [
        sentence(`${heading}에 대해 이야기했다.`, first, Math.min(first + 1, last)),
        index === 1
          ? sentence("치즈케이크가 맛있었다며 다시 가고 싶다고 했다.", first, first)
          : sentence(
              "시청자의 댓글을 읽으며 반응했다.",
              Math.min(first + 2, last),
              Math.min(first + 3, last),
              index === 2,
            ),
      ];
      if (index === 0) sentences.push(sentence("또 만나자고 인사했다.", last, last));
      return { ...window, heading, sentences };
    });
    return {
      overview: {
        sentences: [
          "노래 사이사이에 근황과 카페에서 먹은 케이크 이야기를 했다.",
          "다음 방송은 금요일 밤으로 예정했고 시청자에게 케이크 추천을 부탁했다.",
        ],
        topics: [
          { label: "케이크", segments: [2, 5, 8] },
          { label: "방송 일정", segments: [3, 6] },
          { label: "인사", segments: [1, 10] },
        ],
      },
      segments,
    };
  }

  return {
    captions: async (item, _clock, alone) => {
      const rows = alone ? [] : item === "0" ? captions : item === "5" ? opening : [];
      return rows.map(([start, end, text]) => ({ start, end, text }));
    },
    summary: async (item) => {
      const found = state(item);
      const stale = found.edits.size > 0 || found.added.length > 0;
      const playable = item === "0" || item === "5";
      if (item === "0") return { playable, stale, ...summary() };
      return { playable, stale: false, overview: null, segments: playable ? windows() : [] };
    },
    view: async (item, clock, shown) => view(item, shown, clock.on === "remote"),
    edit: async (item, revision, edit, clock, shown) => {
      if (revision !== state(item).revision || !apply(item, edit))
        throw new Error("미리보기의 스크립트가 바뀌었어요.");
      return view(item, shown, clock.on === "remote");
    },
  };
}
