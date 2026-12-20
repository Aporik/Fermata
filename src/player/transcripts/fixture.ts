import type { ItemId, SummaryClaim, SummaryView, TranscriptOption } from "../../desktop/bindings";
import type { Edit, Row, TranscriptSource, View } from "./source";

/** Made-up speech of a chat stream, with a song the run skipped. */
const speech: [start: number, end: number, text: string][] = [
  [0, 4.2, "こんばんは、みなさん聞こえてますか？"],
  [4.6, 9.8, "今日は雑談しながらゆっくりやっていきます。"],
  [10.4, 15, "最近カフェで新しいケーキを食べたんですよ。"],
  [15.5, 21, "チーズケーキがすごく美味しくて、また行きたいです。"],
  [21.4, 27, "それじゃあ一曲だけ歌ってみようかな。"],
  [210, 216, "ありがとうございました！ちょっと緊張しました。"],
  [216.5, 222, "次は来週の予定についてお話しします。"],
  [222.4, 229, "金曜日の夜にまた配信する予定です。"],
  [229.5, 236, "コメントでケーキのおすすめを教えてください。"],
];

const captions: [start: number, end: number, text: string][] = [
  [0, 4, "こんばんは みなさん聞こえてますか"],
  [4.6, 10, "今日は雑談しながら ゆっくりやっていきます"],
  [10.4, 15, "最近カフェで新しいケーキを食べました"],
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
  rows.push({
    key: "s0",
    kind: "skipped",
    start: time(27.5),
    end: time(208),
    text: "",
    target: null,
    edit: null,
  });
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

  function claim(text: string, from: number, to: number, playable = true): SummaryClaim {
    const rows = speech.slice(from, to).map(([start, , line]) => ({ start, text: line }));
    const start = rows[0].start;
    return { text, start, rows, seek: playable ? { version: null, start } : null };
  }

  return {
    captions: async (item, _clock, alone) =>
      item === "0" && !alone ? captions.map(([start, end, text]) => ({ start, end, text })) : [],
    summary: async (item) => {
      const found = state(item);
      return {
        playable: item === "0" || item === "5",
        stale: found.edits.size > 0 || found.added.length > 0,
        claims:
          item === "0"
            ? [
                claim("시청자에게 소리가 잘 들리는지 물었다.", 0, 1),
                claim("최근 카페에서 먹은 치즈케이크가 맛있어 다시 가고 싶다고 했다.", 2, 4),
                claim("노래를 마치고 조금 긴장했다고 말했다.", 5, 6, false),
                claim("다음 방송은 금요일 저녁으로 예정했다.", 6, 8),
                claim("시청자에게 댓글로 케이크를 추천해 달라고 했다.", 8, 9),
              ]
            : [],
      };
    },
    view: async (item, clock, shown) => view(item, shown, clock.on === "remote"),
    edit: async (item, revision, edit, clock, shown) => {
      if (revision !== state(item).revision || !apply(item, edit))
        throw new Error("미리보기의 스크립트가 바뀌었어요.");
      return view(item, shown, clock.on === "remote");
    },
  };
}
