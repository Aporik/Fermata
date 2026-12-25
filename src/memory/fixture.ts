import type {
  ChannelId,
  ChannelMoment,
  EmbeddingModelState,
  ItemId,
  ItemMemoryDetail,
  MemoryDetailMoment,
  MemoryFetchProgress,
  MemoryHit,
  MemoryIndexProgress,
  MemoryItemInfo,
  MemoryLine,
  MemoryRagAnswer,
  MemorySearchResults,
  MemorySong,
  MemorySourceKind,
  PeriodFilter,
  ReadAloudMatch,
  SearchFilter,
  SongAnchor,
} from "../desktop/bindings";
import { fold, wordsOf } from "../organize/fold";
import type { OrganizeSource } from "../organize/source";
import type { PlayerSource } from "../player/source";
import { readBy } from "./rows";
import { appendNote, type MemorySource } from "./source";

const SIZE = 333_590_944;
/** Milliseconds between steps of the made-up download and run. */
const STEP = 400;
const CELL = 300;
/** A search with one of these words finds talk beside it, but none of it answers. */
const UNANSWERED = ["우주", "없는이야기"];

/** Made-up songs, by their keys. */
const songs = {
  lamp: { key: "song-lamp", title: "종이 등불", artist: "Lumen" },
  tide: { key: "song-tide", title: "Paper Tide", artist: "Kite & Co." },
  snow: { key: "song-snow", title: "첫눈 우체국", artist: "Lumen" },
};
type SongName = keyof typeof songs;

/** Start, the words, and their Korean when it is saved. */
type Spoken = [start: number, text: string, korean?: string];

interface Read {
  lines: [first: number, last: number];
  text: string;
  paid?: boolean;
  question?: boolean;
}

interface Broadcast {
  item: ItemId;
  title: string;
  daysAgo: number;
  length: number;
  saved: boolean;
  source: MemorySourceKind;
  sung: [start: number, song: SongName][];
  spoken: Spoken[];
  terms: [term: string, count: number][];
  moments: Pick<MemoryDetailMoment, "kind" | "tS" | "label" | "quote" | "quoteKo">[];
  /** Chat, by the first and last line that read it. */
  read?: Read[];
  summary?: Pick<ItemMemoryDetail, "overview" | "topics" | "segments">;
}

const broadcasts: Broadcast[] = [
  {
    item: "0",
    title: "겨울밤 작업실 라이브 · 첫눈이 내리던 날",
    daysAgo: 3,
    length: 5400,
    saved: false,
    source: "remote_caption",
    sung: [
      [620, "snow"],
      [2410, "lamp"],
    ],
    spoken: [
      [12, "こんばんは、聞こえていますか。", "안녕하세요, 들리시나요?"],
      [31, "今日は雪が降りましたね。", "오늘은 눈이 내렸네요."],
      [560, "最初は雪の歌から始めます。", "먼저 눈 노래로 시작할게요."],
      [890, "雪の歌は毎年歌いたくなります。", "눈 노래는 해마다 부르고 싶어져요."],
      [
        1510,
        "お知らせです。新しいグッズの予約が始まります。",
        "공지예요. 새 굿즈 예약이 시작돼요.",
      ],
      [1522, "受付は一月十日までです。", "접수는 1월 10일까지예요."],
      [2705, "ケーキを食べながら話しましょう。"],
      [4120, "次の配信は土曜日です。", "다음 방송은 토요일이에요."],
    ],
    terms: [
      ["雪", 14],
      ["グッズ", 6],
      ["ケーキ", 3],
    ],
    moments: [
      {
        kind: "fan_stamp",
        tS: 31,
        label: "初雪の話",
        quote: "今日は雪が降りましたね。",
        quoteKo: "오늘은 눈이 내렸네요.",
      },
      {
        kind: "song_talk",
        tS: 890,
        label: "눈 노래는 해마다 다시 부르고 싶어진다고 했어요.",
        quote: "雪の歌は毎年歌いたくなります。",
        quoteKo: "눈 노래는 해마다 부르고 싶어져요.",
      },
      {
        kind: "announcement",
        tS: 1510,
        label: "お知らせ",
        quote: "お知らせです。新しいグッズの予約が始まります。",
        quoteKo: "공지예요. 새 굿즈 예약이 시작돼요.",
      },
      {
        kind: "reaction_peak",
        tS: 2705,
        label: "42",
        quote: "ケーキを食べながら話しましょう。",
        quoteKo: null,
      },
    ],
  },
  {
    item: "1",
    title: "오후의 피아노 연습실",
    daysAgo: 12,
    length: 2241,
    saved: true,
    source: "publisher_caption",
    sung: [
      [180, "tide"],
      [905, "lamp"],
      [1500, "tide"],
    ],
    spoken: [
      [20, "今日はピアノを練習します。", "오늘은 피아노를 연습할게요."],
      [150, "この曲は左手が難しいです。", "이 곡은 왼손이 어려워요."],
      [430, "ピアノの音が少し大きいかな。", "피아노 소리가 조금 큰가요?"],
      [1190, "ランプの歌は冬に合いますね。", "등불 노래는 겨울에 어울리네요."],
      [1204, "ピアノだけでも歌えます。", "피아노만으로도 부를 수 있어요."],
      [1960, "来週もピアノの部屋で会いましょう。", "다음 주에도 피아노 방에서 만나요."],
    ],
    terms: [
      ["ピアノ", 18],
      ["左手", 7],
    ],
    moments: [
      {
        kind: "song_talk",
        tS: 1190,
        label: "등불 노래가 겨울과 피아노 반주에 어울린다고 했어요.",
        quote: "ランプの歌は冬に合いますね。",
        quoteKo: "등불 노래는 겨울에 어울리네요.",
      },
    ],
  },
  {
    item: "5",
    title: "새벽 라디오 · 청취자 사연 모음",
    daysAgo: 24,
    length: 3805,
    saved: true,
    source: "transcript",
    sung: [],
    spoken: [
      [760, "ラジオの時間です。", "라디오 시간이에요."],
      [812, "一つ目のお便りを読みます。", "첫 번째 사연을 읽을게요."],
      [846, "駅で傘をなくした話です。", "역에서 우산을 잃어버린 이야기예요."],
      [
        1300,
        "お知らせがあります。春に小さな公演を開催します。",
        "공지가 있어요. 봄에 작은 공연을 열어요.",
      ],
      [1316, "チケットは二月一日からです。", "티켓은 2월 1일부터예요."],
      [1620, "朝ごはんは何を食べましたか。", "아침으로 뭘 먹었나요?"],
      [1628, "パンとスープを食べました。", "빵과 수프를 먹었어요."],
      [1652, "ラジオの曲は誰が", "라디오 곡은 누가"],
      [1656, "作ったんですか。", "만들었나요?"],
      [1664, "友だちが作ってくれました。", "친구가 만들어 줬어요."],
      [1702, "眠れない夜にいつも聞いています。", "잠이 안 오는 밤마다 듣고 있어요."],
      [1730, "傘は見つかりましたか。", "우산은 찾았나요?"],
      [1738, "駅の人が預かっていました。", "역 직원이 맡아 두고 있었어요."],
      [1770, "次の公演はどこですか。", "다음 공연은 어디인가요?"],
      [1779, "海の近くの小さなホールです。", "바다 근처의 작은 공연장이에요."],
      [1810, "ケーキは何味が好きですか。", "케이크는 무슨 맛을 좋아하나요?"],
      [1818, "りんごのケーキが好きです。", "사과 케이크를 좋아해요."],
      [2100, "二つ目のお便りはケーキの作り方です。", "두 번째 사연은 케이크 만드는 법이에요."],
      [2480, "雪の日は電車が遅れますね。", "눈 오는 날은 전철이 늦네요."],
      [3490, "ピアノの公演も考えています。", "피아노 공연도 생각하고 있어요."],
    ],
    terms: [
      ["お便り", 12],
      ["傘", 9],
      ["公演", 5],
      ["ケーキ", 4],
    ],
    moments: [
      {
        kind: "announcement",
        tS: 1300,
        label: "開催",
        quote: "お知らせがあります。春に小さな公演を開催します。",
        quoteKo: "공지가 있어요. 봄에 작은 공연을 열어요.",
      },
      {
        kind: "reaction_peak",
        tS: 846,
        label: "27",
        quote: "駅で傘をなくした話です。",
        quoteKo: "역에서 우산을 잃어버린 이야기예요.",
      },
    ],
    read: [
      {
        lines: [5, 5],
        text: "朝ごはんは何を食べましたか？",
        question: true,
      },
      {
        lines: [7, 8],
        text: "ラジオの曲は誰が作ったんですか？",
        paid: true,
        question: true,
      },
      { lines: [10, 10], text: "眠れない夜にいつも聞いています" },
      {
        lines: [11, 11],
        text: "傘は見つかりましたか？",
        question: true,
      },
      {
        lines: [13, 13],
        text: "次の公演はどこですか？",
        question: true,
      },
      {
        lines: [15, 15],
        text: "ケーキは何味が好きですか？",
        question: true,
      },
    ],
  },
  {
    item: "6",
    title: "첫 단독 공연 실황",
    daysAgo: 75,
    length: 4196,
    saved: true,
    source: "transcript",
    sung: [
      [95, "lamp"],
      [1210, "tide"],
      [2890, "snow"],
    ],
    spoken: [
      [15, "ようこそ、最初の公演へ。", "첫 공연에 오신 걸 환영해요."],
      [410, "ランプの歌を選んだ理由を話します。", "등불 노래를 고른 이유를 이야기할게요."],
      [428, "三年前にこの部屋で初めて歌いました。", "3년 전에 이 방에서 처음 불렀어요."],
      [445, "今日もあの時と同じランプです。", "오늘도 그때와 같은 등불이에요."],
      [1520, "お知らせです。公演の音源をリリースします。", "공지예요. 공연 음원을 발매해요."],
      [1538, "三月の終わりに聞けます。", "3월 말에 들을 수 있어요."],
      [2240, "練習のあとはいつもケーキを食べました。", "연습이 끝나면 늘 케이크를 먹었어요."],
      [3230, "雪の歌で終わる予定でした。", "눈 노래로 끝낼 예정이었어요."],
      [3960, "また公演で会いましょう。", "또 공연에서 만나요."],
    ],
    terms: [
      ["公演", 16],
      ["ランプ", 11],
      ["練習", 6],
    ],
    moments: [
      {
        kind: "announcement",
        tS: 1520,
        label: "リリース",
        quote: "お知らせです。公演の音源をリリースします。",
        quoteKo: "공지예요. 공연 음원을 발매해요.",
      },
      {
        kind: "reaction_peak",
        tS: 2240,
        label: "58",
        quote: "練習のあとはいつもケーキを食べました。",
        quoteKo: "연습이 끝나면 늘 케이크를 먹었어요.",
      },
    ],
    summary: {
      overview: [
        "첫 단독 공연에서 세 곡을 부르고, 사이마다 곡을 고른 이유와 준비 과정을 이야기했어요.",
        "공연 음원은 3월 말에 발매한다고 알렸어요.",
      ],
      topics: [
        { label: "곡을 고른 이유", segments: [1] },
        { label: "음원 발매", segments: [2] },
        { label: "연습 뒷이야기", segments: [3, 4] },
      ],
      segments: [
        {
          id: 1,
          startS: 410,
          endS: 1200,
          heading: "종이 등불을 고른 이유",
          sentences: [
            { text: "3년 전 같은 방에서 처음 부른 곡이라 첫 순서로 골랐어요.", startS: 428 },
            { text: "무대의 등불도 그때 쓰던 것이에요.", startS: 445 },
          ],
        },
        {
          id: 2,
          startS: 1520,
          endS: 2200,
          heading: "공연 음원 발매",
          sentences: [
            { text: "이번 공연의 음원을 발매해요.", startS: 1520 },
            { text: "3월 말부터 들을 수 있어요.", startS: 1538 },
          ],
        },
        {
          id: 3,
          startS: 2240,
          endS: 2880,
          heading: "연습이 끝난 뒤의 케이크",
          sentences: [{ text: "연습을 마치면 늘 케이크를 먹었어요.", startS: 2240 }],
        },
        {
          id: 4,
          startS: 3230,
          endS: 4190,
          heading: "마지막 인사",
          sentences: [
            { text: "원래는 눈 노래로 끝낼 예정이었어요.", startS: 3230 },
            { text: "다음 공연에서 다시 만나자고 했어요.", startS: 3960 },
          ],
        },
      ],
    },
  },
];

/** Broadcasts that captions can still be fetched for, past those above. */
const UNCACHED = 4;

function dayBefore(days: number) {
  const date = new Date();
  date.setDate(date.getDate() - days);
  return date;
}

function infoOf(broadcast: Broadcast): MemoryItemInfo {
  const date = dayBefore(broadcast.daysAgo);
  const day = [date.getFullYear(), date.getMonth() + 1, date.getDate()];
  return {
    title: broadcast.title,
    date: day.map((part) => String(part).padStart(2, "0")).join("-"),
    durationSeconds: broadcast.length,
    hasMedia: broadcast.saved,
    representativeVersion: broadcast.saved ? "preview" : null,
  };
}

const sungOf = ({ sung }: Broadcast): MemorySong[] =>
  sung.map(([startS, song]) => ({ ...songs[song], startS }));

/** The song that ended up to 90 seconds before a line, and the one within 60 seconds after it. */
function linesOf(broadcast: Broadcast): MemoryLine[] {
  const sung = sungOf(broadcast);
  return broadcast.spoken.map(([startS, text, textKo]) => ({
    startS,
    endS: startS + 8,
    isLyric: false,
    afterSong:
      sung.findLast(
        (song) => startS >= (song.startS ?? 0) + 200 && startS < (song.startS ?? 0) + 330,
      )?.key ?? null,
    beforeSong:
      sung.find((song) => (song.startS ?? 0) >= startS && (song.startS ?? 0) <= startS + 60)?.key ??
      null,
    text,
    textKo: textKo ?? null,
  }));
}

const titleOf = (...keys: (string | null)[]) =>
  Object.values(songs).find(({ key }) => keys.includes(key))?.title ?? null;

function within(broadcast: Broadcast, period: PeriodFilter) {
  if (period === "all") return true;
  if (period.last_days !== undefined) return broadcast.daysAgo < period.last_days;
  const date = dayBefore(broadcast.daysAgo);
  return date.getFullYear() === period.month.year && date.getMonth() + 1 === period.month.month;
}

const sings = (broadcast: Broadcast, key: string) =>
  sungOf(broadcast).some((song) => song.key === key);

/** Whether `anchor` keeps a line of a broadcast. */
function anchored(broadcast: Broadcast, line: MemoryLine | undefined, anchor: SongAnchor | null) {
  if (!anchor) return true;
  if (anchor.relation === "same_stream") return sings(broadcast, anchor.songKey);
  const beside = anchor.relation === "after_song" ? line?.afterSong : line?.beforeSong;
  return beside === anchor.songKey;
}

const readOf = ({ read, spoken }: Broadcast): ReadAloudMatch[] =>
  (read ?? []).map(({ lines: [lineIdx, endLineIdx], text, paid, question }) => {
    const spokenTS = spoken[lineIdx]?.[0] ?? 0;
    return {
      lineIdx,
      endLineIdx,
      spokenTS,
      chatText: text,
      paid: !!paid,
      isQuestion: !!question,
    };
  });

/** Each question with the line after it, which answers it. */
const answersOf = (broadcast: Broadcast): Broadcast["moments"] =>
  readOf(broadcast)
    .filter(({ isQuestion }) => isQuestion)
    .map(({ endLineIdx, spokenTS, chatText }) => {
      const answer = broadcast.spoken[endLineIdx + 1];
      return {
        kind: "qa",
        tS: spokenTS,
        label: chatText,
        quote: answer?.[1] ?? "",
        quoteKo: answer?.[2] ?? null,
      };
    });

function momentsOf(broadcast: Broadcast): MemoryDetailMoment[] {
  const lines = linesOf(broadcast);
  const moments = [...broadcast.moments, ...answersOf(broadcast)];
  moments.sort((a, b) => (a.tS ?? 0) - (b.tS ?? 0));
  return moments.map((moment) => {
    const songKey = lines.find(({ startS }) => startS === moment.tS)?.afterSong ?? null;
    return { ...moment, songKey, songTitle: titleOf(songKey) };
  });
}

/** What the first two hits said, or that nothing answers. */
function answerTo(query: string, hits: MemoryHit[]): MemoryRagAnswer {
  const answers = hits.length > 0 && !UNANSWERED.some((word) => query.includes(word));
  if (!answers)
    return {
      hasEvidence: false,
      bullets: [],
      note: "분석된 방송에서 관련 근거를 찾지 못했어요.",
      citations: [],
      estimated: true,
    };
  const citations = hits.slice(0, 8).map(({ line, ...hit }, index) => ({
    n: index + 1,
    item: hit.item,
    title: hit.title,
    date: hit.date,
    durationSeconds: hit.durationSeconds,
    hasMedia: hit.hasMedia,
    representativeVersion: hit.representativeVersion,
    startS: line.startS,
    endS: line.endS,
    quote: line.text,
    quoteKo: line.textKo,
    songTitle: hit.songTitle,
  }));
  return {
    hasEvidence: true,
    bullets: citations.slice(0, 2).map(({ n, quote, quoteKo }) => ({
      claim: `“${quoteKo ?? quote}”라고 말했어요.`,
      cites: [n],
    })),
    note: "",
    citations,
    estimated: true,
  };
}

/** Two silent hours, so that the preview bar moves. */
function silence() {
  const rate = 3000;
  const second = new Uint8Array(rate).fill(128);
  const length = rate * 7200;
  const head = new DataView(new ArrayBuffer(44));
  const write = (at: number, text: string) =>
    text.split("").forEach((letter, index) => head.setUint8(at + index, letter.charCodeAt(0)));
  write(0, "RIFF");
  head.setUint32(4, 36 + length, true);
  write(8, "WAVEfmt ");
  head.setUint32(16, 16, true);
  head.setUint16(20, 1, true);
  head.setUint16(22, 1, true);
  head.setUint32(24, rate, true);
  head.setUint32(28, rate, true);
  head.setUint16(32, 1, true);
  head.setUint16(34, 8, true);
  write(36, "data");
  head.setUint32(40, length, true);
  const parts = Array.from({ length: 7200 }, () => second);
  return URL.createObjectURL(new Blob([head.buffer, ...parts], { type: "audio/wav" }));
}

/** Made-up broadcasts of the preview's first channel. Other channels have none. */
export function memoryFixture(options: {
  organize: Pick<OrganizeSource, "userWork" | "setNotes">;
  player: Pick<PlayerSource, "playable">;
}): MemorySource {
  let model: EmbeddingModelState = { state: "notInstalled", size: SIZE };
  let indexing: MemoryIndexProgress = {
    running: false,
    stage: "syncing",
    total: 0,
    done: 0,
    embedded: 0,
    error: null,
  };
  let fetching: MemoryFetchProgress = {
    running: false,
    paused: false,
    total: 0,
    done: 0,
    fetched: 0,
    skippedSignIn: 0,
    error: null,
  };
  let uncached = UNCACHED;
  let run: ReturnType<typeof setInterval> | undefined;
  let fetch: ReturnType<typeof setInterval> | undefined;
  let file: string | undefined;
  let endRag: (() => void) | undefined;
  const of = (channel: ChannelId) => (channel === "studio" ? broadcasts : []);
  const find = (item: ItemId) => broadcasts.find((broadcast) => broadcast.item === item);
  const filtered = (channel: ChannelId, period: PeriodFilter) =>
    of(channel).filter((broadcast) => within(broadcast, period));
  const vectors = (channel: ChannelId) => (of(channel).length ? indexing.embedded : 0);

  function moments(channel: ChannelId, filter: SearchFilter) {
    return filtered(channel, filter.period).flatMap((broadcast): ChannelMoment[] => {
      const lines = linesOf(broadcast);
      return momentsOf(broadcast)
        .filter((moment) => {
          const line = lines.find(({ startS }) => startS === moment.tS);
          return (
            (filter.moment === null || moment.kind === filter.moment) &&
            anchored(broadcast, line, filter.anchor)
          );
        })
        .map((moment) => ({ item: broadcast.item, ...infoOf(broadcast), ...moment }));
    });
  }

  function search(channel: ChannelId, query: string, filter: SearchFilter): MemorySearchResults {
    const words = wordsOf(query);
    const near = filter.moment === null ? undefined : moments(channel, { ...filter, anchor: null });
    const hits = filtered(channel, filter.period).flatMap((broadcast): MemoryHit[] =>
      linesOf(broadcast).flatMap((line, lineIdx): MemoryHit[] => {
        const hay = fold(`${line.text}\n${line.textKo ?? ""}`);
        const score = words.filter((word) => hay.includes(word)).length / words.length;
        const marked =
          near?.some(
            ({ item, tS }) =>
              item === broadcast.item && Math.abs((tS ?? 0) - (line.startS ?? 0)) <= 30,
          ) ?? true;
        if (!(score > 0) || !marked || !anchored(broadcast, line, filter.anchor)) return [];
        return [
          {
            item: broadcast.item,
            ...infoOf(broadcast),
            songTitle: titleOf(line.afterSong, line.beforeSong),
            chunkIdx: lineIdx,
            startS: line.startS,
            endS: line.endS,
            text: line.text,
            score,
            lineIdx,
            line,
          },
        ];
      }),
    );
    hits.sort((a, b) => (b.score ?? 0) - (a.score ?? 0));
    const items = [...new Set(hits.map(({ item }) => item))].slice(0, 15);
    return {
      hits,
      streams: items.flatMap((item) => {
        const broadcast = find(item);
        if (!broadcast) return [];
        const last = Math.max(...broadcast.spoken.map(([start]) => start));
        const cells = Array.from({ length: Math.floor(last / CELL) + 1 }, (_, index) => ({
          startS: index * CELL,
          intensity: hits
            .filter((hit) => hit.item === item && Math.floor((hit.startS ?? 0) / CELL) === index)
            .reduce((most, hit) => Math.min(1, most + (hit.score ?? 0) * 0.6), 0),
        }));
        return [{ item, ...infoOf(broadcast), peak: 1, cells }];
      }),
      semantic: vectors(channel) > 0,
    };
  }

  function download() {
    let percent = 0;
    model = { state: "downloading", percent: null, retrying: false, size: SIZE };
    const timer = setInterval(() => {
      percent += 9;
      if (percent < 100) {
        model = { state: "downloading", percent, retrying: false, size: SIZE };
        return;
      }
      clearInterval(timer);
      model = { state: "preparing" };
      setTimeout(() => (model = { state: "ready" }), STEP * 3);
    }, STEP);
  }

  return {
    playable: (item) => options.player.playable(item),
    mediaUrl: () => (file ??= silence()),
    overview: async (channel) => {
      const all = of(channel);
      const terms = new Map<string, { streams: number; count: number }>();
      for (const [term, count] of all.flatMap((broadcast) => broadcast.terms)) {
        const known = terms.get(term) ?? { streams: 0, count: 0 };
        terms.set(term, { streams: known.streams + 1, count: known.count + count });
      }
      const months = new Map<string, { year: number; month: number; count: number }>();
      for (const { daysAgo } of all) {
        const date = dayBefore(daysAgo);
        const [year, month] = [date.getFullYear(), date.getMonth() + 1];
        const known = months.get(`${year}-${month}`);
        months.set(`${year}-${month}`, { year, month, count: (known?.count ?? 0) + 1 });
      }
      const told = all.flatMap(momentsOf);
      return {
        indexed: all.length,
        embedded: vectors(channel),
        qaCount: told.filter(({ kind }) => kind === "qa").length,
        songTalkCount: told.filter(({ kind }) => kind === "song_talk").length,
        terms: [...terms]
          .map(([term, counts]) => ({ term, ...counts }))
          .sort((a, b) => b.streams - a.streams || b.count - a.count),
        totalItems: all.length && 9,
        availableSongs: Object.values(songs)
          .map((song) => ({ ...song, count: all.filter((one) => sings(one, song.key)).length }))
          .filter(({ count }) => count > 0),
        availableMonths: [...months.values()],
        embeddingModel: model,
        ragTier: all.length ? "local12b" : null,
        indexing: { ...indexing, running: indexing.running && all.length > 0 },
        uncachedRemote: all.length && uncached,
        fetching: { ...fetching, running: fetching.running && all.length > 0 },
      };
    },
    streams: async (channel, period) =>
      filtered(channel, period).map((broadcast) => ({
        item: broadcast.item,
        ...infoOf(broadcast),
        songs: [...new Set(sungOf(broadcast).map(({ key }) => key))],
        terms: broadcast.terms.map(([term, count]) => ({ term, count, firstS: null })),
      })),
    detail: async (item) => {
      const broadcast = find(item);
      if (!broadcast) return null;
      const first = (term: string) =>
        broadcast.spoken.find(([, text]) => text.includes(term))?.[0] ?? 0;
      return {
        item,
        ...infoOf(broadcast),
        sourceKind: broadcast.source,
        overview: [],
        topics: [],
        segments: [],
        ...broadcast.summary,
        moments: momentsOf(broadcast),
        songs: sungOf(broadcast),
        readAloud: readOf(broadcast),
        terms: broadcast.terms.map(([term, count]) => ({ term, count, firstS: first(term) })),
      };
    },
    context: async (item, center, reach) => {
      const broadcast = find(item);
      if (!broadcast) return { lines: [], songs: [], readAloud: [] };
      const [from, to] = [center - reach, center + reach];
      const lines = linesOf(broadcast)
        .map((line, idx) => ({ ...line, idx }))
        .filter(({ startS, endS }) => (endS ?? 0) >= from && (startS ?? 0) <= to);
      return {
        lines,
        readAloud: readOf(broadcast).filter((match) =>
          lines.some(({ idx }) => readBy([match], idx).length > 0),
        ),
        songs: sungOf(broadcast).filter(
          ({ startS }) => (startS ?? 0) >= from && (startS ?? 0) <= to,
        ),
      };
    },
    search: async (channel, query, filter) => search(channel, query, filter),
    summarizeSearch: async (channel, query, filter) => {
      endRag?.();
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(resolve, STEP * 2);
        endRag = () => {
          clearTimeout(timer);
          reject(new Error("answer summary was cancelled"));
        };
      });
      return answerTo(query, search(channel, query, filter).hits);
    },
    cancelRag: async () => endRag?.(),
    moments: async (channel, filter) => moments(channel, filter),
    termAppearances: async (channel, term, filter) =>
      filtered(channel, filter.period)
        .toReversed()
        .flatMap((broadcast) =>
          linesOf(broadcast)
            .map((line, lineIdx) => ({
              item: broadcast.item,
              ...infoOf(broadcast),
              songTitle: titleOf(line.afterSong, line.beforeSong),
              lineIdx,
              line,
            }))
            .filter(
              ({ line }) => line.text.includes(term) && anchored(broadcast, line, filter.anchor),
            ),
        ),
    index: async (channel) => {
      if (indexing.running || !of(channel).length) return;
      const total = broadcasts.length;
      const stage = "embedding";
      indexing = { running: true, stage, total, done: 0, embedded: 0, error: null };
      run = setInterval(() => {
        if (indexing.stage === "song_talk") {
          clearInterval(run);
          indexing = { ...indexing, running: false };
          return;
        }
        const done = indexing.done + 1;
        indexing = {
          ...indexing,
          stage: done < total ? "embedding" : "song_talk",
          done,
          embedded: done,
        };
      }, STEP * 4);
    },
    cancelIndexing: async () => {
      clearInterval(run);
      indexing = { ...indexing, running: false };
    },
    fetchCaptions: async (channel) => {
      if (fetching.running || !of(channel).length) return;
      const total = uncached;
      fetching = {
        running: true,
        paused: false,
        total,
        done: 0,
        fetched: 0,
        skippedSignIn: 0,
        error: null,
      };
      let paused = false;
      fetch = setInterval(() => {
        // It gives way to a save once.
        if (fetching.done === 1 && !paused) {
          paused = true;
          fetching = { ...fetching, paused };
          return;
        }
        const done = fetching.done + 1;
        uncached -= 1;
        // The last one is for members.
        const fetched = Math.min(done, total - 1);
        fetching = {
          ...fetching,
          running: done < total,
          paused: false,
          done,
          fetched,
          skippedSignIn: done - fetched,
        };
        if (done >= total) clearInterval(fetch);
      }, STEP * 5);
    },
    cancelCaptionFetch: async () => {
      clearInterval(fetch);
      fetching = { ...fetching, running: false, paused: false };
    },
    prepareModel: async () => {
      if (model.state === "notInstalled") download();
      return model;
    },
    retryModel: async () => {
      download();
      return model;
    },
    appendNote: (item, line) => appendNote(options.organize, item, line),
  };
}
