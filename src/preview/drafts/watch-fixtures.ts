// One made-up recording that every live video of the drafts shares. Times are in seconds.

export interface Song {
  title: string;
  artist: string;
  start: number;
  end: number;
}

/** How busy the chat is along a recording, from 0 to 1. */
export const chatDensity = Array.from({ length: 160 }, (_, index) => {
  const wave = Math.sin(index / 5) + Math.sin(index / 13 + 2) + Math.sin(index * 1.7) / 2;
  return Math.max(0.06, (wave + 2.5) / 5) ** 2;
});

/** Titles that the channel already sang before this recording. */
export const sungBefore = ["창문을 두드리는 비", "작은 등불", "막차가 지나간 뒤"];

export const songs: Song[] = [
  { title: "창문을 두드리는 비", artist: "느린오후 녹음실", start: 192, end: 431 },
  { title: "ゆうがたの手紙", artist: "물결다방", start: 525, end: 782 },
  { title: "작은 등불", artist: "느린오후 녹음실", start: 930, end: 1168 },
  { title: "막차가 지나간 뒤", artist: "물결다방", start: 1420, end: 1702 },
  { title: "さざなみワルツ", artist: "느린오후 녹음실", start: 1985, end: 2246 },
  { title: "다음 겨울에도", artist: "느린오후 녹음실", start: 2510, end: 2804 },
];

export const firstNotes = `첫 곡 전에 나누는 이야기가 좋아요
7:11 끝나고 나오는 이야기, 나중에 클립으로 만들기
19:28 마지막 화음이 원곡과 달라요
41:50 비 오는 날 재생목록에 넣을 곡`;

export const description = [
  "오늘도 찾아와 주셔서 고마워요.",
  "앞부분은 신청곡, 뒷부분은 느긋한 이야기로 채웠어요. 소리가 작으면 이어폰을 써 보세요.",
];

export const captionTracks = [
  {
    value: "ko",
    label: "한국어",
    lines: [
      "오늘은 조용한 노래를 많이 부를게요",
      "창밖에 비가 오네요",
      "천천히 시작해 볼까요",
      "다음 곡은 조금 더 느려요",
    ],
  },
  {
    value: "ja",
    label: "日本語",
    lines: [
      "今日は静かな歌をたくさん歌いますね",
      "外は雨が降っていますね",
      "ゆっくり始めましょうか",
      "次の曲はもう少しゆっくりです",
    ],
  },
];

/** Songs a setlist line can point to. */
export const knownSongs = [
  ...songs.map(({ title, artist }) => ({ title, artist })),
  { title: "작은 우산", artist: "물결다방" },
  { title: "창가의 화분", artist: "Mokuyo" },
  { title: "さよなら電車", artist: "Mokuyo" },
  { title: "Slow Lantern", artist: "Mokuyo" },
];

/** A line reads `time title / artist`. Without an artist it is not a song. */
export const setlistTexts = [
  {
    source: "@slow-walker",
    kind: "comment",
    text: `타임라인 남겨요. 오늘도 좋았어요!

0:00 인사
3:12 창문을 두드리는 비 / 느린오후 녹음실
8:45 ゆうがたの手紙 / 물결다방
15:30 작은 등불 / 느린오후 녹음실
23:40 막차가 지나간 뒤 / 물결다방
28:30 신청곡 고르기
33:05 이름을 잊은 자장가 / 별밤
41:50 다음 겨울에도 / 느린오후 녹음실`,
  },
  {
    source: "영상 챕터",
    kind: "chapters",
    text: `0:00 시작
3:12 창문을 두드리는 비
8:45 ゆうがたの手紙
15:30 작은 등불
20:00 잡담
41:50 마지막 곡`,
  },
  {
    source: "@asagiri-note",
    kind: "comment",
    text: `3:14 창문을 두드리는 비 / 느린오후
8:47 ゆうがたの手紙 / 물결다방
15:33 작은 등불 / 느린오후
33:08 さざなみワルツ / 느린오후`,
  },
] as const;

export interface ChatMessage {
  author: string;
  text: string;
  role?: "owner" | "moderator" | "member";
  /** The amount of a paid message. */
  paid?: string;
  /** What a membership message says by itself. */
  joined?: string;
  /** Set when the text is not Korean. */
  translation?: string;
}

const openings: ChatMessage[] = [
  { author: "창가자리", text: "안녕하세요!" },
  { author: "mokuren", text: "こんばんは！", translation: "안녕하세요!" },
  { author: "따뜻한우유", text: "오늘도 기다렸어요", role: "member" },
  { author: "느린오후 녹음실", text: "다들 어서 오세요. 소리 괜찮나요?", role: "owner" },
  { author: "느린걸음", text: "소리 딱 좋아요" },
  {
    author: "asagiri",
    text: "この曲だいすきです",
    translation: "이 노래 정말 좋아해요",
    role: "member",
  },
  { author: "밤산책", text: "첫 곡부터 벌써 눈물이 나요" },
  { author: "녹음실지기", text: "신청곡은 게시글 댓글로 부탁드려요", role: "moderator" },
  { author: "종이배", text: "겨울마다 이 방송이 생각나요", paid: "₩10,000" },
  { author: "열두시반", text: "비 소리랑 같이 들으니까 좋네요", role: "member" },
  { author: "tsukimi", text: "声がきれい", translation: "목소리가 예뻐요" },
  { author: "구름한조각", text: "", joined: "새 회원" },
  { author: "라디오키드", text: "신청곡 받아 주셔서 고맙습니다. 일주일 동안 이 시간만 기다렸어요" },
];

const replies = ["👏👏👏", "좋아요", "여기 클립 따고 싶다", "다음 곡도 기대돼요"];

export const chat: ChatMessage[] = [
  ...openings,
  ...openings
    .filter(({ role, paid, joined }) => role !== "owner" && !paid && !joined)
    .map(({ author, role }, index) => ({ author, role, text: replies[index % replies.length] })),
];
