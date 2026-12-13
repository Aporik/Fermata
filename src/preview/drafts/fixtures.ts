import type { Status } from "../../ui/components/status";
import { artwork } from "../artwork";

// Made-up channels and videos. Nothing here describes a real one.

export interface Channel {
  id: string;
  name: string;
  handle: string;
  /** The others only appear in videos of registered ones. */
  registered: boolean;
  automatic: boolean;
  status?: Status;
  image?: string;
}

export interface Video {
  id: string;
  channelId: string;
  kind: "video" | "live" | "short";
  title: string;
  publishedOn: string;
  durationSeconds: number;
  thumbnail?: string;
  status?: Status;
  /** Set for a broadcast that has not ended. `startsAt` is a local time. */
  broadcast?: { state: "live" | "scheduled"; startsAt: string };
  /** When the files arrived. Without it there are no files. */
  savedOn?: string;
  membersOnly: boolean;
  hidden: boolean;
  /** Watched part, from 0 to 1. */
  watched?: number;
  tags: string[];
  /** Ids of the other channels in the video. */
  collaborators: string[];
}

export interface Playlist {
  id: string;
  name: string;
  /** Set when the playlist belongs to a channel on YouTube. */
  channelId?: string;
  items: PlaylistItem[];
}

interface PlaylistItem {
  videoId: string;
  addedOn: string;
}

export interface Post {
  id: string;
  channelId: string;
  membersOnly: boolean;
  text: string;
  image?: string;
  poll?: { total: number; options: { label: string; percent: number }[] };
}

export const channels: Channel[] = [
  {
    id: "slow-afternoon",
    name: "느린오후 녹음실",
    handle: "@slow_afternoon",
    registered: true,
    automatic: true,
    status: "recording",
  },
  {
    id: "ripple-cafe",
    name: "물결다방",
    handle: "@ripple_cafe",
    registered: true,
    automatic: true,
    status: "collecting",
    image: artwork(5),
  },
  {
    id: "star-radio",
    name: "별밤 라디오",
    handle: "@star_radio",
    registered: false,
    automatic: false,
  },
  { id: "mokuyo", name: "Mokuyo", handle: "@mokuyo", registered: false, automatic: false },
];

type Details = Partial<Omit<Video, "id" | "channelId" | "kind" | "title" | "savedOn">> & {
  saved?: boolean;
};
type Entry = [title: string, publishedOn: string, length: string, details?: Details];

/** The collection ran on three days. */
function savedDay(publishedOn: string) {
  if (publishedOn >= "2026-12-01") return "2026-12-12";
  return publishedOn >= "2026-11-22" ? "2026-12-09" : "2026-12-04";
}

function list(channelId: string, kind: Video["kind"], entries: Entry[]): Video[] {
  return entries.map(([title, publishedOn, length, { saved, ...details } = {}], index) => ({
    id: `${channelId}-${kind}-${index + 1}`,
    channelId,
    kind,
    title,
    publishedOn,
    durationSeconds: length.split(":").reduce((total, part) => total * 60 + Number(part), 0),
    // Every third one has no picture, to show the neutral fill.
    thumbnail:
      index % 3 === 1 ? undefined : artwork(channelId.length * 7 + kind.length * 5 + index),
    savedOn: saved ? savedDay(publishedOn) : undefined,
    membersOnly: false,
    hidden: false,
    tags: [],
    collaborators: [],
    ...details,
  }));
}

const saved = { saved: true };

export const videos: Video[] = [
  ...list("slow-afternoon", "video", [
    [
      "겨울 창가에서 친 느린 왈츠",
      "2026-12-11",
      "3:30",
      { status: "downloading", tags: ["피아노"] },
    ],
    ["작은 앰프로 녹음한 저녁 산책", "2026-12-07", "3:47", { status: "queued", tags: ["기타"] }],
    ["帰り道のスケッチ", "2026-11-29", "4:21", { ...saved, tags: ["피아노"] }],
    ["찻잔이 식기 전에", "2026-11-29", "4:21", { ...saved, collaborators: ["ripple-cafe"] }],
    ["첫눈 오는 골목", "2026-11-25", "4:38", { ...saved, tags: ["기타"] }],
    [
      "비 오는 날, 창가에서 친 피아노",
      "2026-11-25",
      "42:18",
      { ...saved, collaborators: ["ripple-cafe"], tags: ["피아노"] },
    ],
    ["유리병 속 멜로디", "2026-11-21", "4:55", { ...saved, watched: 0.7 }],
    ["오래된 녹음기의 소리", "2026-11-17", "5:12", { status: "fileMissing" }],
    ["夜明けまえのメモ", "2026-11-13", "5:29", { ...saved, tags: ["피아노"] }],
    ["계단참에서 부른 노래", "2026-11-09", "5:46", { membersOnly: true, status: "signInNeeded" }],
    ["바람이 세게 분 날의 합주", "2026-11-05", "6:03"],
    ["책장 넘기는 소리와 기타", "2026-11-01", "6:20", { tags: ["기타"] }],
    ["여름 끝자락, 열린 창문", "2026-10-28", "6:37"],
    ["연습하다 멈춘 곳", "2026-10-20", "2:08", { hidden: true }],
  ]),
  ...list("slow-afternoon", "live", [
    [
      "첫눈 온 밤의 노래방",
      "2026-12-13",
      "1:12:08",
      { broadcast: { state: "live", startsAt: "2026-12-13T21:00" }, tags: ["노래"] },
    ],
    [
      "겨울 노래 신청받아요",
      "2026-12-14",
      "0:00",
      { broadcast: { state: "scheduled", startsAt: "2026-12-14T20:00" } },
    ],
    [
      "일요일 밤, 신청곡을 천천히",
      "2026-12-08",
      "1:45:00",
      { status: "downloading", tags: ["노래"] },
    ],
    [
      "회원과 함께 고른 겨울 노래",
      "2026-11-30",
      "2:15:00",
      { membersOnly: true, status: "signInNeeded" },
    ],
    ["피아노 조율하며 나눈 이야기", "2026-11-26", "2:30:00", { ...saved, tags: ["이야기"] }],
    [
      "물결다방 사장님과 합주",
      "2026-11-26",
      "2:30:00",
      { ...saved, collaborators: ["ripple-cafe"] },
    ],
    ["ゆっくり歌う夜", "2026-11-22", "2:45:00", { ...saved, tags: ["노래"] }],
    ["새벽 두 시의 녹음실", "2026-11-22", "2:45:00", saved],
    [
      "첫 합주를 마치고 나눈 이야기",
      "2026-11-18",
      "3:00:00",
      { ...saved, watched: 0.7, tags: ["이야기"] },
    ],
    ["카세트테이프를 정리하는 날", "2026-11-14", "3:15:00", { ...saved, tags: ["이야기"] }],
    ["비 소리 들으며 즉흥 연주", "2026-11-10", "1:28:10"],
    ["장비를 모두 바꿔 봤어요", "2026-11-06", "2:02:45", { tags: ["이야기"] }],
  ]),
  ...list("slow-afternoon", "short", [
    ["오늘의 첫 음", "2026-12-10", "0:24", saved],
    ["손가락 푸는 20초", "2026-12-06", "0:20", { ...saved, watched: 0.3 }],
    ["고양이가 누른 건반", "2026-12-02", "0:31"],
    ["페달 소리만 모았어요", "2026-11-28", "0:45", saved],
    ["さいごの一音", "2026-11-24", "0:18"],
    ["메트로놈과 눈싸움", "2026-11-20", "0:52"],
    ["창밖 전철 시간표", "2026-11-16", "0:27"],
    ["녹음 직전의 심호흡", "2026-11-12", "0:15", saved],
  ]),
  ...list("ripple-cafe", "video", [
    ["문 열기 전 카페의 소리", "2026-12-09", "8:02", saved],
    ["원두 가는 박자에 맞춰", "2026-12-01", "3:15", saved],
    ["雨の日のブレンド", "2026-11-23", "5:40", { ...saved, collaborators: ["slow-afternoon"] }],
    ["창가 자리 연주회", "2026-11-12", "12:34"],
  ]),
  ...list("ripple-cafe", "live", [
    [
      "문 닫고 하는 송년 이야기",
      "2026-12-15",
      "0:00",
      { broadcast: { state: "scheduled", startsAt: "2026-12-15T22:30" } },
    ],
    ["마감하고 부르는 노래", "2026-12-05", "1:12:30", { ...saved, watched: 0.45 }],
    ["단골이 고른 열 곡", "2026-11-19", "1:40:08"],
  ]),
];

/** The last one was added first. */
const items = (...ids: string[]): PlaylistItem[] =>
  ids.map((videoId, index) => ({ videoId, addedOn: `2026-12-${String(12 - index)}` }));
const own = (kind: Video["kind"], ...numbers: number[]) =>
  numbers.map((number) => `slow-afternoon-${kind}-${number}`);

export const playlists: Playlist[] = [
  { id: "rainy-day", name: "비 오는 날", items: items(...own("video", 6, 2, 14, 3, 5, 1)) },
  { id: "night-work", name: "밤샘 작업", items: items(...own("live", 7, 5, 9)) },
  { id: "short-breaths", name: "짧은 숨", items: items(...own("short", 1, 2, 4, 8)) },
  {
    id: "piano-notes",
    name: "피아노 노트",
    channelId: "slow-afternoon",
    items: items(...own("video", 1, 3, 6, 9)),
  },
  {
    id: "with-friends",
    name: "친구와 합주",
    channelId: "slow-afternoon",
    items: items(...own("video", 4, 6), ...own("live", 6)),
  },
];

export const posts: Post[] = [
  {
    id: "post-1",
    channelId: "slow-afternoon",
    membersOnly: false,
    text: "오늘 밤 아홉 시에 노래방송을 열어요.\n신청곡은 이 글에 남겨 주세요!\n신청곡 목록 → https://example.com/requests",
  },
  {
    id: "post-2",
    channelId: "slow-afternoon",
    membersOnly: false,
    text: "다음 커버는 어떤 분위기가 좋을까요?",
    poll: {
      total: 1204,
      options: [
        { label: "눈 오는 날의 발라드", percent: 62 },
        { label: "따뜻한 재즈 왈츠", percent: 38 },
      ],
    },
  },
  {
    id: "post-3",
    channelId: "slow-afternoon",
    membersOnly: true,
    text: "회원분들께만 먼저 알려 드려요. 다음 방송에서 새 곡을 조금 들려드릴게요.",
  },
  {
    id: "post-4",
    channelId: "slow-afternoon",
    membersOnly: false,
    text: "녹음실 창밖 풍경이에요. 다들 따뜻하게 지내세요.",
    image: artwork(11),
  },
];
