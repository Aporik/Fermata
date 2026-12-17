import type {
  CheckDto,
  PromotionDto,
  RecordingDto,
  TrashEntryDto,
  TrashedDto,
  VersionDto,
} from "../desktop/bindings";
import type { LiveSource } from "./source";

const minute = 60_000;
const day = 86_400_000;

function at(offset: number) {
  return new Date(Date.now() + offset).toISOString();
}

function version(
  id: string,
  origin: VersionDto["origin"],
  representative: boolean,
  ranges: [number, number][],
  media: VersionDto["media"],
): VersionDto {
  return {
    id,
    origin,
    representative,
    ranges: ranges.map(([start, end]) => ({ start, end })),
    media,
  };
}

function check(
  candidate: string,
  against: string,
  fields: Pick<CheckDto, "verdict" | "reasons" | "defects" | "matchRate" | "outcome">,
): CheckDto {
  return {
    candidate,
    against,
    stage: "vod",
    method: "alignment",
    why: null,
    elapsedMs: 48_000,
    at: at(-2 * day),
    ...fields,
  };
}

function trashed(versionId: string, reason: TrashedDto["reason"], ago: number): TrashedDto {
  return {
    version: versionId,
    origin: "recording",
    reason,
    at: at(-ago),
    expires: at(7 * day - ago),
  };
}

/**
 * Item IDs match the channel fixture: 0 records, 1 could not be compared, 2 waits to record,
 * 5 kept an excerpt of its recording, and 6 discarded its recording as covered.
 */
function promotions(): PromotionDto[] {
  const base = {
    nextProbe: null,
    seen: null,
    saving: null,
    failures: [0, 0] as [number, number],
    applying: false,
    trash: [],
  };
  return [
    {
      ...base,
      item: "1",
      title: "오후의 피아노 연습실",
      ended: at(-5 * 60 * minute),
      nextProbe: at(25 * minute),
      seen: "post_live",
      settled: null,
      uncertain: true,
      checks: [
        {
          ...check("1-replay", "1-rec", {
            verdict: "uncertain",
            reasons: ["low_match"],
            defects: [],
            matchRate: 0.62,
            outcome: "kept_both",
          }),
          stage: "post_live",
          method: "broadcast",
        },
      ],
      versions: [
        version("1-rec", "recording", true, [[12, 2240]], {
          kind: "video",
          quality: 1080,
          length: 2228,
        }),
        version("1-replay", "postLive", false, [[0, 2241]], {
          kind: "video",
          quality: 720,
          length: 2241,
        }),
      ],
    },
    {
      ...base,
      item: "5",
      title: "새벽 라디오 · 청취자 사연 모음",
      ended: at(-3 * day),
      settled: { reason: "vod_compared", at: at(-2 * day) },
      uncertain: false,
      checks: [
        check("5-vod", "5-rec", {
          verdict: "defects",
          reasons: [],
          defects: [{ kind: "silence", start: 2530, end: 2645 }],
          matchRate: 0.97,
          outcome: "excerpted",
        }),
      ],
      versions: [
        version("5-vod", "vod", true, [[0, 3820]], { kind: "video", quality: 1080, length: 3820 }),
        version("5-excerpt", "excerpt", false, [[2528, 2648]], {
          kind: "video",
          quality: 1080,
          length: 120,
        }),
      ],
      trash: [trashed("5-rec", "excerpted", 2 * day)],
    },
    {
      ...base,
      item: "6",
      title: "첫 단독 공연 실황",
      ended: at(-4 * day),
      settled: { reason: "vod_compared", at: at(-day) },
      uncertain: false,
      checks: [
        check("6-vod", "6-rec", {
          verdict: "equivalent",
          reasons: [],
          defects: [],
          matchRate: 0.99,
          outcome: "covered",
        }),
      ],
      versions: [
        version("6-vod", "vod", true, [[0, 5400]], { kind: "video", quality: 1440, length: 5400 }),
      ],
      trash: [trashed("6-rec", "covered", day)],
    },
  ];
}

function recordings(): RecordingDto[] {
  return [
    {
      item: "0",
      state: {
        state: "recording",
        started: at(-40 * minute),
        delay: 12,
        part: 2,
        bytes: 1_200_000_000,
        gaps: [{ from: 1810, to: 1846 }],
        signedIn: false,
      },
    },
    { item: "2", state: { state: "waiting", next: at(20 * minute), said: "upcoming" } },
  ];
}

/** Pretends to record and promote. Files cannot open, and restoring moves only the record. */
export function liveFixture(): LiveSource {
  const list = promotions();
  const sizes: Record<string, number> = { "5-rec": 2_140_000_000, "6-rec": 1_830_000_000 };
  let orphan: TrashEntryDto | undefined = {
    path: "trash/7f2c9a.mkv",
    size: 120_000_000,
    item: null,
    title: null,
    version: null,
  };
  function entries(): TrashEntryDto[] {
    const discarded = list.flatMap((promotion) =>
      promotion.trash.map((version) => ({
        path: `trash/${version.version}.mkv`,
        size: sizes[version.version] ?? null,
        item: promotion.item,
        title: promotion.title,
        version,
      })),
    );
    return orphan ? [...discarded, orphan] : discarded;
  }
  function find(item: string) {
    const found = list.find((promotion) => promotion.item === item);
    if (!found) throw new Error("이 항목에는 라이브 버전 기록이 없어요.");
    return found;
  }
  return {
    recordings: async () => recordings(),
    subscribe: async (listener) => {
      // A stream that never aired, reported once the window follows recordings.
      window.setTimeout(
        () => listener({ item: "7", state: { state: "missed", reason: "never_aired" } }),
        300,
      );
    },
    promotions: async () => structuredClone(list),
    promotion: async (item) => {
      const found = list.find((promotion) => promotion.item === item);
      return found ? structuredClone(found) : null;
    },
    settle: async (item) => {
      find(item).settled = { reason: "requested", at: at(0) };
    },
    openVersion: async () => {
      throw new Error("미리보기에서는 실제 파일을 열 수 없어요.");
    },
    trash: async () => {
      const all = entries();
      return { size: all.reduce((sum, entry) => sum + (entry.size ?? 0), 0), entries: all };
    },
    restore: async (item, id) => {
      const promotion = find(item);
      const discarded = promotion.trash.find((entry) => entry.version === id);
      if (!discarded) throw new Error("휴지통에 없는 버전이에요.");
      promotion.trash = promotion.trash.filter((entry) => entry !== discarded);
      promotion.versions.push(version(id, discarded.origin, false, [], null));
    },
    deleteTrash: async (paths) => {
      for (const promotion of list)
        promotion.trash = promotion.trash.filter(
          (entry) => !paths.includes(`trash/${entry.version}.mkv`),
        );
      if (orphan && paths.includes(orphan.path)) orphan = undefined;
    },
  };
}
