// One made-up recording that every live video of the drafts shares. Times are in seconds.

export interface Song {
  title: string;
  artist: string;
  start: number;
  end: number;
}

export const songs: Song[] = [
  { title: "창문을 두드리는 비", artist: "느린오후 녹음실", start: 192, end: 431 },
  { title: "ゆうがたの手紙", artist: "물결다방", start: 525, end: 782 },
  { title: "작은 등불", artist: "느린오후 녹음실", start: 930, end: 1168 },
  { title: "막차가 지나간 뒤", artist: "물결다방", start: 1420, end: 1702 },
  { title: "さざなみワルツ", artist: "느린오후 녹음실", start: 1985, end: 2246 },
  { title: "다음 겨울에도", artist: "느린오후 녹음실", start: 2510, end: 2804 },
];

export const notes = [
  { at: 431, text: "여기 끝나고 나오는 이야기가 좋아요. 나중에 클립으로 만들기." },
  { at: 1168, text: "마지막 화음이 원곡과 달라요." },
  { at: 2510, text: "비 오는 날 재생목록에 넣을 곡." },
];

export const description = [
  "오늘도 찾아와 주셔서 고마워요.",
  "앞부분은 신청곡, 뒷부분은 느긋한 이야기로 채웠어요. 소리가 작으면 이어폰을 써 보세요.",
];

export const captions = [
  "오늘은 조용한 노래를 많이 부를게요",
  "창밖에 비가 오네요",
  "천천히 시작해 볼까요",
  "다음 곡은 조금 더 느려요",
];

export interface ChatMessage {
  author: string;
  text: string;
  member?: boolean;
  /** Set when the text is not Korean. */
  translation?: string;
}

const openings: ChatMessage[] = [
  { author: "창가자리", text: "안녕하세요!" },
  { author: "mokuren", text: "こんばんは！", translation: "안녕하세요!" },
  { author: "따뜻한우유", text: "오늘도 기다렸어요", member: true },
  { author: "느린걸음", text: "소리 딱 좋아요" },
  {
    author: "asagiri",
    text: "この曲だいすきです",
    translation: "이 노래 정말 좋아해요",
    member: true,
  },
  { author: "밤산책", text: "첫 곡부터 벌써 눈물이 나요" },
  { author: "종이배", text: "퇴근길에 듣는 중이에요" },
  { author: "열두시반", text: "비 소리랑 같이 들으니까 좋네요", member: true },
  { author: "tsukimi", text: "声がきれい", translation: "목소리가 예뻐요" },
  { author: "라디오키드", text: "신청곡 받아 주셔서 고맙습니다. 일주일 동안 이 시간만 기다렸어요" },
];

const replies = ["👏👏👏", "좋아요", "여기 클립 따고 싶다", "다음 곡도 기대돼요"];

export const chat: ChatMessage[] = [
  ...openings,
  ...openings.map(({ author, member }, index) => ({
    author,
    member,
    text: replies[index % replies.length],
  })),
  ...openings,
];
