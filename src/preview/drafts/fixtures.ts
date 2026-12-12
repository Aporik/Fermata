import type { Status } from "../../ui/components/status";
import { artwork } from "../artwork";

// Made-up channels and videos. Nothing here describes a real one.

export interface Channel {
  id: string;
  name: string;
  handle: string;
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
  saved: boolean;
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
  videoIds: string[];
}

export const channels: Channel[] = [
  {
    id: "slow-afternoon",
    name: "느린오후 녹음실",
    handle: "@slow_afternoon",
    automatic: true,
    status: "recording",
  },
  {
    id: "ripple-cafe",
    name: "물결다방",
    handle: "@ripple_cafe",
    automatic: true,
    status: "collecting",
    image: artwork(5),
  },
];

type Details = Partial<Omit<Video, "id" | "channelId" | "kind" | "title">>;
type Entry = [title: string, publishedOn: string, length: string, details?: Details];

function list(channelId: string, kind: Video["kind"], entries: Entry[]): Video[] {
  return entries.map(([title, publishedOn, length, details], index) => ({
    id: `${channelId}-${kind}-${index + 1}`,
    channelId,
    kind,
    title,
    publishedOn,
    durationSeconds: length.split(":").reduce((total, part) => total * 60 + Number(part), 0),
    // Every third one has no picture, to show the neutral fill.
    thumbnail:
      index % 3 === 1 ? undefined : artwork(channelId.length * 7 + kind.length * 5 + index),
    saved: false,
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
    ["마감하고 부르는 노래", "2026-12-05", "1:12:30", saved],
    ["단골이 고른 열 곡", "2026-11-19", "1:40:08"],
  ]),
];

const playlistItems = (kind: Video["kind"], ...numbers: number[]) =>
  numbers.map((number) => `slow-afternoon-${kind}-${number}`);

export const playlists: Playlist[] = [
  { id: "rainy-day", name: "비 오는 날", videoIds: playlistItems("video", 1, 2, 14, 3, 5, 6) },
  { id: "night-work", name: "밤샘 작업", videoIds: playlistItems("live", 5, 3, 7) },
  { id: "short-breaths", name: "짧은 숨", videoIds: playlistItems("short", 1, 2, 4, 8) },
  {
    id: "piano-notes",
    name: "피아노 노트",
    channelId: "slow-afternoon",
    videoIds: playlistItems("video", 1, 3, 6, 9),
  },
  {
    id: "with-friends",
    name: "친구와 합주",
    channelId: "slow-afternoon",
    videoIds: [...playlistItems("video", 4, 6), ...playlistItems("live", 4)],
  },
];

export const ownPlaylists = playlists.filter((playlist) => !playlist.channelId);

export const findChannel = (id: string) => channels.find((channel) => channel.id === id)!;
export const findVideo = (id: string) => videos.find((video) => video.id === id)!;
export const findPlaylist = (id: string) => playlists.find((playlist) => playlist.id === id)!;
export const playlistVideos = (playlist: Playlist) => playlist.videoIds.map(findVideo);
