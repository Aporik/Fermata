import type {
  LibraryItem,
  LibraryResults,
  MediaState,
  Published,
  SourceId,
} from "../desktop/bindings";
import { artwork } from "../preview/artwork";
import type { LibrarySource } from "./source";

const observed = "2026-12-16T12:15:00Z";
const youtube: SourceId = { provider: "youtube", id: "dQw4w9WgXcQ" };
const rows: [string, string, MediaState, Published | null, boolean][] = [
  [
    "겨울밤 작업실 라이브 · 첫눈이 내리던 날 · 봄을 기다리며 치는 쇼팽 녹턴 전곡, 그리고 청취자 신청곡과 즉흥 연주까지 이어지는 세 시간 특별 방송",
    "달빛 작업실",
    "saved",
    { precision: "exact", at: "2026-12-16T12:15:00Z" },
    true,
  ],
  [
    "오후의 피아노 연습실",
    "달빛 작업실",
    "metadataOnly",
    { precision: "day", on: "2026-12-12" },
    true,
  ],
  [
    "소극장 공연 리허설",
    "달빛 작업실",
    "fileMissing",
    { precision: "approximate", ago: 3, unit: "week", observed },
    true,
  ],
  [
    "새벽 라디오 · 청취자 사연 모음",
    "산책하는 오후",
    "metadataOnly",
    { precision: "approximate", ago: 2, unit: "month", observed },
    true,
  ],
  ["가족 여행 2019 · 제주 바다", "공연 기록", "saved", null, false],
  ["첫 단독 공연 실황 (직캠)", "공연 기록", "saved", { precision: "day", on: "2025-04-02" }, false],
];
const items: LibraryItem[] = rows.map(([title, channelName, media, published, linked], index) => ({
  id: String(index),
  title,
  channel: channelName,
  channelName,
  source: linked ? youtube : null,
  published,
  durationSeconds: 1850 + index * 391,
  media,
  hasThumbnail: linked,
}));

function source(all: LibraryItem[]): LibrarySource {
  return {
    search: async ({ text, filter }): Promise<LibraryResults> => {
      const words = text.toLowerCase().split(/\s+/).filter(Boolean);
      const found = all.filter((item) =>
        words.every((word) => `${item.title} ${item.channelName}`.toLowerCase().includes(word)),
      );
      const saved = found.filter((item) => item.media !== "metadataOnly");
      const metadataOnly = found.filter((item) => item.media === "metadataOnly");
      const shown = { all: found, saved, metadataOnly }[filter];
      return {
        items: structuredClone(shown),
        counts: { all: found.length, saved: saved.length, metadataOnly: metadataOnly.length },
      };
    },
    open: async () => {
      throw new Error("미리보기에서는 실제 파일을 열 수 없어요.");
    },
    reveal: async () => {
      throw new Error("미리보기에서는 폴더를 열 수 없어요.");
    },
    thumbnailUrl: (item) => (item.hasThumbnail ? artwork(Number(item.id)) : undefined),
  };
}

export const libraryFixtures: Record<string, () => LibrarySource> = {
  library: () => source(items),
  "library-empty": () => source([]),
  "library-loading": () => ({ ...source(items), search: () => new Promise(() => {}) }),
};
