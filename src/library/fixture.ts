import type {
  ChannelId,
  LibraryItem,
  LibraryPlaylist,
  LibraryPost,
  LibraryResults,
  MediaState,
  PlaylistDetail,
  Published,
  SearchScope,
  Song,
  SongHit,
  SourceId,
  SungLine,
  TextPart,
  TranscriptHit,
} from "../desktop/bindings";
import { fold } from "../organize/fold";
import { artwork } from "../preview/artwork";
import { placed, previewSong, songStats } from "../songs/fixture";
import type { LibrarySource } from "./source";

const observed = "2026-12-16T12:15:00Z";
const youtube: SourceId = { provider: "youtube", id: "video0_____" };
const rows: [string, string, string, MediaState, Published | null, boolean][] = [
  [
    "겨울밤 작업실 라이브 · 첫눈이 내리던 날 · 봄을 기다리며 치는 쇼팽 녹턴 전곡, 그리고 청취자 신청곡과 즉흥 연주까지 이어지는 세 시간 특별 방송",
    "studio",
    "달빛 작업실",
    "saved",
    { precision: "exact", at: "2026-12-16T12:15:00Z" },
    true,
  ],
  [
    "오후의 피아노 연습실",
    "studio",
    "달빛 작업실",
    "metadataOnly",
    { precision: "day", on: "2026-12-12" },
    true,
  ],
  [
    "소극장 공연 리허설",
    "studio",
    "달빛 작업실",
    "fileMissing",
    { precision: "approximate", ago: 3, unit: "week", observed },
    true,
  ],
  [
    "새벽 라디오 · 청취자 사연 모음",
    "walk",
    "산책하는 오후",
    "metadataOnly",
    { precision: "approximate", ago: 2, unit: "month", observed },
    true,
  ],
  ["가족 여행 2019 · 제주 바다", "local", "공연 기록", "saved", null, false],
  [
    "첫 단독 공연 실황 (직캠)",
    "local",
    "공연 기록",
    "saved",
    { precision: "day", on: "2025-04-02" },
    false,
  ],
];
const items: LibraryItem[] = rows.map(
  ([title, channel, channelName, media, published, linked], index) => ({
    id: String(index),
    title,
    channel,
    channelName,
    source: linked
      ? index === 0
        ? youtube
        : { provider: "youtube", id: `video${index}`.padEnd(11, "_") }
      : null,
    published,
    durationSeconds: 1850 + index * 391,
    media,
    hasThumbnail: linked,
    broadcast: index === 0,
    watched: index === 0 ? 60 : null,
  }),
);

/** The items that carry each tag. */
const tagged: Record<string, number[]> = { singing: [0], chat: [0, 3], cover: [1], 라디오: [3] };

const posts: LibraryPost[] = [
  {
    id: "post-1",
    channel: "studio",
    channelName: "달빛 작업실",
    source: { provider: "youtube", id: "UgfixturePost01" },
    audience: "public",
    body: "오늘 밤 9시에 겨울 피아노 신청곡 방송을 열어요.\n듣고 싶은 곡을 투표로 골라 주세요.",
    published: { precision: "day", on: "2026-12-16" },
    imageCount: 2,
    poll: {
      choices: [
        { text: "쇼팽 녹턴 모음", percentage: "58%" },
        { text: "드뷔시 달빛", percentage: "27%" },
        { text: "자작곡 즉흥 연주", percentage: "15%" },
      ],
      total: "1.4K votes",
    },
    video: null,
    repost: null,
    edited: true,
    revisionCount: 1,
  },
  {
    id: "post-2",
    channel: "studio",
    channelName: "달빛 작업실",
    source: { provider: "youtube", id: "UgfixturePost02" },
    audience: "members",
    body: "회원 전용 리허설 악보와 세트리스트 메모를 정리해 두었어요.",
    published: { precision: "exact", at: "2026-12-14T11:30:00Z" },
    imageCount: 1,
    poll: null,
    video: {
      video: "video0_____",
      title: items[0].title,
      item: items[0].id,
      playable: true,
    },
    repost: null,
    edited: false,
    revisionCount: 0,
  },
  {
    id: "post-3",
    channel: "walk",
    channelName: "산책하는 오후",
    source: { provider: "youtube", id: "UgfixturePost03" },
    audience: "public",
    body: "주말 합동 라디오 공지를 공유해요.",
    published: { precision: "approximate", ago: 4, unit: "day", observed },
    imageCount: 0,
    poll: null,
    video: null,
    repost: {
      authorName: "달빛 작업실",
      body: "토요일 저녁 소극장 공연 리허설을 함께 진행합니다.",
      imageCount: 1,
    },
    edited: false,
    revisionCount: 0,
  },
];

const playlistDetails: PlaylistDetail[] = [
  {
    playlist: {
      id: "pl-winter",
      name: "겨울 피아노 라이브 모음",
      source: { provider: "youtube", id: "PLfixtureWinter01" },
      publisher: "UCmoonstudio__________",
      publisherChannel: "studio",
      publisherName: "달빛 작업실",
      observed: "2026-12-16T12:15:00Z",
      entryCount: 6,
      availableCount: 4,
      unavailableCount: 2,
      removedCount: 2,
      coverItem: items[0],
      matchedEntry: null,
    },
    entries: [
      {
        video: "video0_____",
        title: items[0].title,
        uploader: "UCmoonstudio__________",
        uploaderChannel: "studio",
        uploaderName: "달빛 작업실",
        availability: "available",
        item: items[0],
      },
      {
        video: "video0_____",
        title: items[0].title,
        uploader: "UCmoonstudio__________",
        uploaderChannel: "studio",
        uploaderName: "달빛 작업실",
        availability: "available",
        item: items[0],
      },
      {
        video: "video1_____",
        title: items[1].title,
        uploader: "UCmoonstudio__________",
        uploaderChannel: "studio",
        uploaderName: "달빛 작업실",
        availability: "available",
        item: items[1],
      },
      {
        video: "video2_____",
        title: "비공개로 바뀐 소극장 리허설 (마지막 확인 제목)",
        uploader: "UCmoonstudio__________",
        uploaderChannel: "studio",
        uploaderName: "달빛 작업실",
        availability: "unavailable",
        item: items[2],
      },
      {
        video: "gonevideo01",
        title: "삭제된 게스트 합주 클립",
        uploader: "UCguestduo____________",
        uploaderChannel: null,
        uploaderName: null,
        availability: "unavailable",
        item: null,
      },
      {
        video: "untracked01",
        title: "아직 저장하지 않은 앙코르 영상",
        uploader: "UCwalk________________",
        uploaderChannel: "walk",
        uploaderName: "산책하는 오후",
        availability: "available",
        item: null,
      },
    ],
    removed: [
      {
        video: "video0_____",
        occurrence: 2,
        title: items[0].title,
        uploader: "UCmoonstudio__________",
        uploaderChannel: "studio",
        uploaderName: "달빛 작업실",
        seen: "2026-12-14T08:00:00Z",
        item: items[0],
      },
      {
        video: "removed0001",
        title: "목록에서 빠진 작년 겨울 앙코르",
        occurrence: 1,
        uploader: null,
        uploaderChannel: null,
        uploaderName: null,
        seen: "2026-12-09T08:00:00Z",
        item: null,
      },
    ],
  },
  {
    playlist: {
      id: "pl-radio",
      name: "새벽 라디오 다시 듣기",
      source: { provider: "youtube", id: "PLfixtureRadio02" },
      publisher: "UCwalk________________",
      publisherChannel: "walk",
      publisherName: "산책하는 오후",
      observed: "2026-12-15T18:00:00Z",
      entryCount: 1,
      availableCount: 1,
      unavailableCount: 0,
      removedCount: 0,
      coverItem: items[3],
      matchedEntry: null,
    },
    entries: [
      {
        video: "video3_____",
        title: items[3].title,
        uploader: "UCwalk________________",
        uploaderChannel: "walk",
        uploaderName: "산책하는 오후",
        availability: "available",
        item: items[3],
      },
    ],
    removed: [],
  },
];

const firstSnow = previewSong("첫눈의 노래", "달빛 합창단");
const lanterns = previewSong("Paper Lanterns", "Glass Harbor");
const walk = previewSong("겨울 산책", "달빛 합창단");
const glass = previewSong("Glass Garden", "Glass Harbor");
const tide = previewSong("Low Tide", "Northbound");

/** Made-up songs sung on some of the items, by item index and start. */
const sung: [number, number | null, Song[]][] = [
  [0, 95, [firstSnow]],
  [0, 410, [lanterns]],
  [0, 1260, [walk, lanterns]],
  [0, 1680, [firstSnow]],
  [1, 120, [glass]],
  [1, 540, [firstSnow]],
  [1, 900, [tide]],
  [1, 1500, [firstSnow]],
  [3, 60, [lanterns]],
  [3, 400, [tide]],
  [5, 300, [firstSnow]],
  [5, null, [previewSong("Morning Static", null)]],
];

/**
 * Made-up transcript segments of some of the items, by item index, start and source. Item 0's
 * are rows of the watch panel's preview transcript.
 */
/** Item, start, text, source, and whether the text joins the next row's. */
const spoken: [number, number | null, string, string, boolean][] = [
  [0, 17, "最近カフェで新しいケーキを食べたんですよ。", "generated", false],
  [
    0,
    112,
    "今日は雑談しながらゆっくりやっていきます。チーズケーキがすごく美味しくて、また行きたいです。",
    "generated",
    true,
  ],
  [1, 75, "연습은 천천히, 첫 소절부터 다시", "generated", false],
  [3, 30, "리허설이라 조명이 아직 어두워요", "subtitles.ko.vtt", false],
  [5, null, "지도 밖의 첫 인사", "generated", false],
];

/** `text` in parts, each folded word's matches marked. */
function marked(text: string, words: string[]): TextPart[] {
  const folded = fold(text);
  const marks = Array.from({ length: text.length }, () => false);
  for (const word of words) {
    for (let at = folded.indexOf(word); at !== -1; at = folded.indexOf(word, at + 1))
      marks.fill(true, at, at + word.length);
  }
  const parts: TextPart[] = [];
  for (let index = 0; index < text.length; index += 1) {
    const last = parts.at(-1);
    const mark = marks[index] ?? false;
    if (last && last.marked === mark) last.text += text.charAt(index);
    else parts.push({ text: text.charAt(index), marked: mark });
  }
  return parts;
}

/** The made-up performances on `all` whose songs hold every word. */
function sungLines(all: LibraryItem[], words: string[]): SongHit[] {
  if (words.length === 0) return [];
  return sung.flatMap(([index, start, songs], line) => {
    const item = all[index];
    const hay = fold(songs.map((song) => `${song.title} ${song.artist ?? ""}`).join(" "));
    if (!item || !words.every((word) => hay.includes(word))) return [];
    return [
      {
        item,
        key: { kind: "line" as const, snapshot: "preview", line },
        ...placed(item, start),
        songs,
      },
    ];
  });
}

/** `found` as `scope` narrows, sorts and limits it, each entry's channel and date from `of`. */
function scoped<T>(
  found: T[],
  scope: SearchScope,
  of: (entry: T) => { channel: ChannelId; published: Published | null },
) {
  const channels = [...new Set(found.map((entry) => of(entry).channel))];
  const date = (entry: T) => {
    const published = of(entry).published;
    if (!published) return "";
    if (published.precision === "exact") return published.at;
    if (published.precision === "day") return published.on;
    const days = {
      second: 0,
      minute: 0,
      hour: 0,
      day: 1,
      week: 7,
      month: 30,
      year: 365,
      unknown: 0,
    };
    const ago = published.ago * days[published.unit] * 86_400_000;
    return new Date(Date.parse(published.observed) - ago).toISOString();
  };
  const kept = found.filter(
    (entry) => scope.channel === null || of(entry).channel === scope.channel,
  );
  if (scope.sort === "newest") kept.sort((a, b) => date(b).localeCompare(date(a)));
  if (scope.sort === "oldest") kept.sort((a, b) => date(a).localeCompare(date(b)));
  return { shown: structuredClone(kept.slice(0, scope.limit)), count: kept.length, channels };
}

function source(
  all: LibraryItem[],
  allPosts: LibraryPost[],
  allPlaylists: PlaylistDetail[],
): LibrarySource {
  return {
    tags: async () => ["라디오"],
    onAir: async () =>
      all
        .filter((_, index) => index === 1 || index === 3)
        .map((item) => ({ ...item, media: "metadataOnly" })),
    byVideo: async (video) => all.find((item) => item.source?.id === video) ?? null,
    search: async ({ scope, filter, kind, tag }): Promise<LibraryResults> => {
      const trimmed = scope.text.trim();
      const words = [...new Set(fold(trimmed).split(/\s+/).filter(Boolean))].slice(0, 8);
      const lines: Record<string, SungLine> = {};
      const matched = all.filter((item) => {
        if (tag !== null && !tagged[tag]?.includes(Number(item.id))) return false;
        if (kind !== null && kind !== (item.broadcast ? "live" : "videos")) return false;
        if (trimmed !== "" && item.source?.id === trimmed) return true;
        if (words.every((word) => fold(`${item.title} ${item.channelName}`).includes(word)))
          return true;
        const hit = sungLines(all, words).find((line) => line.item.id === item.id);
        if (hit) lines[item.id] = hit;
        return hit !== undefined;
      });
      const found = matched.filter(
        (item) => scope.channel === null || item.channel === scope.channel,
      );
      const saved = found.filter((item) => item.media !== "metadataOnly");
      const metadataOnly = found.filter((item) => item.media === "metadataOnly");
      const shown = scoped(
        matched.filter(
          (item) =>
            filter === "all" ||
            (filter !== "hidden" && (filter === "saved") === (item.media !== "metadataOnly")),
        ),
        scope,
        (item) => item,
      );
      const foundPosts = allPosts.filter((post) => {
        if (trimmed !== "" && post.source.id === trimmed) return true;
        const hay = fold(
          [
            post.channelName,
            post.body,
            post.video?.title ?? "",
            post.repost?.authorName ?? "",
            post.repost?.body ?? "",
            ...(post.poll?.choices.map((c) => c.text) ?? []),
          ].join(" "),
        );
        return words.every((word) => hay.includes(word));
      });
      const shownPosts = scoped(foundPosts, scope, (post) => post);
      const foundPlaylists: LibraryPlaylist[] = [];
      for (const detail of allPlaylists) {
        const header = fold(`${detail.playlist.name} ${detail.playlist.publisherName ?? ""}`);
        if (
          (trimmed !== "" && detail.playlist.source.id === trimmed) ||
          words.every((word) => header.includes(word))
        ) {
          foundPlaylists.push({ ...detail.playlist, matchedEntry: null });
          continue;
        }
        const entry = [...detail.entries, ...detail.removed].find((candidate) => {
          if (trimmed !== "" && candidate.video === trimmed) return true;
          const hay = fold(
            `${header} ${candidate.title ?? ""} ${candidate.uploaderName ?? ""} ${candidate.item?.title ?? ""}`,
          );
          return words.every((word) => hay.includes(word));
        });
        if (entry) {
          foundPlaylists.push({
            ...detail.playlist,
            matchedEntry: entry.title ?? entry.item?.title ?? entry.video,
          });
        }
      }
      foundPlaylists.sort((a, b) => a.name.localeCompare(b.name));
      return {
        items: shown.shown,
        lines,
        itemChannels: shown.channels,
        counts: {
          all: found.length,
          saved: saved.length,
          metadataOnly: metadataOnly.length,
          hidden: 0,
        },
        posts: shownPosts.shown,
        postCount: shownPosts.count,
        postChannels: shownPosts.channels,
        playlists: structuredClone(foundPlaylists),
        playlistCount: foundPlaylists.length,
      };
    },
    songs: async (scope) => {
      const words = [...new Set(fold(scope.text.trim()).split(/\s+/).filter(Boolean))];
      const found = scoped(sungLines(all, words), scope, (line) => line.item);
      return { lines: found.shown, count: found.count, channels: found.channels };
    },
    transcripts: async (scope) => {
      const words = [...new Set(fold(scope.text.trim()).split(/\s+/).filter(Boolean))].slice(0, 8);
      if (words.length === 0) return { hits: [], count: 0, channels: [] };
      const hits: TranscriptHit[] = [];
      for (const [index, start, line, from, joined] of spoken) {
        const item = all[index];
        if (item && words.every((word) => fold(line).includes(word)))
          hits.push({
            item: structuredClone(item),
            text: marked(line, words),
            ...placed(item, start),
            source: from,
            joined,
          });
      }
      const found = scoped(hits, scope, (hit) => hit.item);
      return { hits: found.shown, count: found.count, channels: found.channels };
    },
    playlists: async () => structuredClone(allPlaylists.map((detail) => detail.playlist)),
    playlist: async (id) =>
      structuredClone(allPlaylists.find((detail) => detail.playlist.id === id) ?? null),
    open: async () => {
      throw new Error("미리보기에서는 실제 파일을 열 수 없어요.");
    },
    browsePlaylist: async () => {
      throw new Error("미리보기에서는 YouTube를 열 수 없어요.");
    },
    reveal: async () => {
      throw new Error("미리보기에서는 폴더를 열 수 없어요.");
    },
    thumbnailUrl: (item) => (item.hasThumbnail ? artwork(Number(item.id)) : undefined),
    ...songStats(
      all,
      sung.flatMap(([index, start, songs]) => {
        const item = all[index];
        return item ? [{ item, start, songs }] : [];
      }),
    ),
  };
}

export const libraryFixtures: Record<string, () => LibrarySource> = {
  library: () => source(items, posts, playlistDetails),
  // Longer than a page of results.
  "library-long": () =>
    source(
      Array.from({ length: 650 }, (_, index) => ({
        ...items[index % items.length],
        id: String(index),
      })),
      posts,
      playlistDetails,
    ),
  "library-empty": () => source([], [], []),
  "library-loading": () => answering(() => new Promise(() => {})),
  "library-fails": () =>
    answering(() => Promise.reject(new Error("the Archive at D:\\Fermata is disconnected"))),
};

/** A library whose every read ends as `answer` does. */
function answering(answer: () => Promise<never>): LibrarySource {
  return {
    ...source(items, posts, playlistDetails),
    search: answer,
    songs: answer,
    transcripts: answer,
    playlists: answer,
    playlist: answer,
    song: answer,
    channelSongs: answer,
  };
}
