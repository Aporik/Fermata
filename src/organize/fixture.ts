import type { CollectionDto, LibraryItem, ScreenshotDto, UserWorkDto } from "../desktop/bindings";
import { artwork } from "../preview/artwork";
import { fold } from "./fold";
import { builtInTags, withTag } from "./tags";
import type { OrganizeSource } from "./source";

// The items of the channels preview, under the same IDs.
const titles = [
  "겨울밤 작업실 라이브 · 첫눈이 내리던 날",
  "오후의 피아노 연습실",
  "신곡 녹음 일지 #04",
  "소극장 공연 리허설",
  "한강에서 만난 늦가을",
  "새벽 라디오 · 청취자 사연 모음",
  "첫 단독 공연 실황",
  "30초 만에 듣는 앙코르 #Shorts",
  "마이크 테스트 #Shorts",
];
const saved = new Set([1, 4, 5, 6]);
const items: LibraryItem[] = titles.map((title, index) => ({
  id: String(index),
  title,
  channel: "studio",
  channelName: "달빛 작업실",
  source: { provider: "youtube", id: `video${index}`.padEnd(11, "_") },
  published: { precision: "day", on: `2026-12-${String(16 - index).padStart(2, "0")}` },
  durationSeconds: index >= 7 ? 28 : 1850 + index * 391,
  media: index === 4 ? "fileMissing" : saved.has(index) ? "saved" : "metadataOnly",
  hasThumbnail: true,
  broadcast: false,
  watched: null,
}));

const others = [
  { channel: "sora", channelName: "Sora Ch. 하늘색 작업실" },
  {
    channel: "long",
    channelName: "별하늘 가상극장 공식 채널 ／ Starlit Virtual Theater Ch.【5기생 합동 라이브】",
  },
  { channel: "j", channelName: "J" },
];

/** As long as a long list in real use, such as `?variant=records-long#collection/c3`. */
const longList = Array.from({ length: 600 }, (_, index) => {
  const item = items[index % items.length];
  const other = others[index % 4];
  return { ...item, ...other, id: String(index), title: `${item.title} ${index + 1}` };
});

const broadcast = builtInTags.slice(0, 4);

const HOUR = 3_600_000;
const wide = { width: 1920, height: 1080 };
/** What a picture may look like: of a stream, a phone, a square, a film and an old broadcast. */
const shapes = [
  wide,
  wide,
  { width: 1080, height: 1920 },
  wide,
  { width: 1080, height: 1080 },
  { width: 2560, height: 1080 },
  { width: 1440, height: 1080 },
  { width: 1080, height: 1350 },
];

/** Beside a twin title, alone, without its PNG, and without its media. */
const moments = [
  { item: "5", version: null, seconds: 754.2, playable: true },
  { item: "1", version: null, seconds: 62.9, playable: true },
  { item: "1", version: "alone", seconds: 12.5, playable: true },
  { item: "6", version: null, seconds: 3725, playable: true, lost: true },
  { item: "4", version: null, seconds: 90, playable: false },
  { item: "gone", version: null, seconds: 8, playable: false },
];

/** `count` screenshots, most of them recent. */
function shotsOf(count: number): ScreenshotDto[] {
  let taken = Date.now();
  return Array.from({ length: count }, (_, index) => {
    const { lost, ...moment } = moments[index % moments.length];
    // A few in a row, then a pause that grows as the list goes back.
    taken -= index % 5 === 0 ? (6 + index * 3) * HOUR : HOUR / 20;
    return {
      ...moment,
      id: `shot${index}`,
      file: `${items.find(({ id }) => id === moment.item)?.title ?? "지운 공연"} 0-01-02.png`,
      seconds: moment.seconds + Math.floor(index / moments.length) * 37,
      picture: lost ? null : shapes[(index * 5) % shapes.length],
      taken: lost ? null : new Date(taken).toISOString(),
    };
  });
}

/** Text as long as any, with no space to break at. */
const longNamed = {
  title:
    "【深夜配信】月明かりの天文台から届ける星座案内と朗読と雑談の五時間耐久放送【#架空天文台放送局／#星見案内係／#初見歓迎】",
  channelName: "架空天文台放送局・星見案内係ルナリアの公式チャンネル【天体観測と朗読と深夜の雑談】",
};

/** Notes of many lengths, for a wall of them. */
const notes = [
  "다시 듣기",
  "3:20 후렴에서 화음이 바뀌는 부분. 피아노 왼손이 한 옥타브 내려간다.",
  "0:42 오프닝\n5:10 마이크 교체\n12:34 첫 사연\n28:00 휴식\n41:15 신청곡 시작",
  "셋리스트 정리는 댓글에 있음. 앙코르만 따로 클립으로 만들기.",
  Array.from({ length: 24 }, (_, index) => `${index + 1}:00 ${index + 1}번째로 적은 줄`).join("\n"),
  "가사 받아 적기\n\n눈이 내리던 밤에\n작은 불빛 하나\n창가에 앉아 너를 기다려",
];

/**
 * Lists, tags, notes and screenshots kept in memory. Edits wait a little, as
 * saving does. `records` picks how much there is.
 */
export function organizeFixture(records: "some" | "long" | "empty" = "some"): OrganizeSource {
  const long = records === "long";
  const held = long ? longList : items;
  const work = new Map<string, UserWorkDto>([
    [
      "5",
      {
        notes: "0:42 오프닝\n12:34 첫 사연\n1:02:10 마지막 곡, 다시 듣기",
        tags: ["chat", "라디오", "사연"],
        offered: broadcast,
        clips: [
          { id: "clip1", name: "오프닝", version: "preview", start: 42, end: 95 },
          { id: "clip2", name: "첫 사연", version: "preview", start: 754, end: 1012 },
        ],
      },
    ],
    ["1", { notes: "", tags: ["cover", "피아노"], offered: ["mv", "cover"], clips: [] }],
  ]);
  if (records === "empty") work.clear();
  else {
    work.set("6", {
      notes: Array.from(
        { length: 14 },
        (_, index) => `${index}:0${index % 6} ${index + 1}번째 곡`,
      ).join("\n"),
      tags: [],
      offered: broadcast,
      // The one clip here that was saved with its time.
      clips: [
        {
          id: "clip3",
          name: "앙코르",
          version: "preview",
          start: 3600,
          end: 3725,
          created: new Date(Date.now() - 200 * HOUR).toISOString(),
        },
      ],
    });
    work.set("4", {
      notes: "0:30 이 파일은 지금 없어요",
      tags: [],
      offered: broadcast,
      clips: [{ id: "clip4", name: "무대 인사", version: "preview", start: 0, end: 30 }],
    });
    work.set("2", { notes: "다음에 다시 듣기", tags: [], offered: broadcast, clips: [] });
    // A sound file, which has no picture to show.
    work.get("1")?.clips.push({
      id: "clip5",
      name: "연습 한 토막",
      version: "preview",
      start: 5,
      end: 9.4,
    });
  }
  if (long)
    work.get("5")?.clips.push(
      ...Array.from({ length: 400 }, (_, index) => ({
        id: `long${index}`,
        name: `클립 ${index + 3}`,
        version: "preview",
        start: index * 20,
        end: index * 20 + 15,
      })),
    );
  let shots = records === "empty" ? [] : shotsOf(long ? 3000 : 26);
  const more = long ? longList.slice(items.length, items.length + 300) : [];
  for (const [index, { id }] of more.entries())
    work.set(id, { notes: notes[index % notes.length], tags: [], offered: [], clips: [] });
  // One of them has a short note, and the other clips and pictures too.
  const listed = long
    ? items.map((item) => (item.id === "2" || item.id === "5" ? { ...item, ...longNamed } : item))
    : items;
  const edited = Date.now();
  let collections: CollectionDto[] =
    records === "empty"
      ? []
      : [
          {
            id: "c1",
            name: "겨울 플레이리스트",
            items: ["5", "1", "gone", "6"],
            added: { "1": "2026-12-20T00:00:00Z", "6": "2026-12-19T00:00:00Z" },
          },
          { id: "c2", name: "다시 볼 공연", items: ["6"], added: {} },
        ];
  if (long)
    collections.push({
      id: "c3",
      name: "긴 재생목록",
      items: longList.map((item) => item.id),
      added: {},
    });
  const hidden = new Set<string>();
  let next = 3;
  const wait = () => new Promise((resolve) => setTimeout(resolve, 120));
  const of = (item: string) =>
    work.get(item) ?? { notes: "", tags: [], offered: broadcast, clips: [] };
  async function edit(item: string, change: (draft: UserWorkDto) => void) {
    await wait();
    const draft = structuredClone(of(item));
    change(draft);
    work.set(item, draft);
    return structuredClone(draft);
  }
  const sorted = () => [...collections].sort((a, b) => a.name.localeCompare(b.name));
  return {
    userWork: async (item) => structuredClone(of(item)),
    setNotes: (item, notes) => edit(item, (draft) => void (draft.notes = notes)),
    setTag: (item, tag, on) =>
      edit(item, (draft) => void (draft.tags = withTag(draft.tags, tag, on))),
    saveClip: (item, clip) =>
      edit(item, (draft) => {
        const index = draft.clips.findIndex((found) => found.id === clip.id);
        const created = index < 0 ? new Date().toISOString() : draft.clips[index].created;
        const saved = { ...clip, id: clip.id ?? `clip${next++}`, created };
        if (index < 0) draft.clips.push(saved);
        else draft.clips[index] = saved;
      }),
    deleteClip: (item, clip) =>
      edit(item, (draft) => void (draft.clips = draft.clips.filter((found) => found.id !== clip))),
    hidden: async () => [...hidden],
    hide: async (ids, on) => {
      await wait();
      for (const id of ids) {
        if (on) hidden.add(id);
        else hidden.delete(id);
      }
    },
    records: async () => {
      await wait();
      return structuredClone({
        items: [...listed, ...more],
        screenshots: shots,
        work: [...work]
          .filter(([, found]) => found.clips.length > 0 || found.notes.trim())
          .map(([item, { notes, clips }], index) => ({
            item,
            edited: new Date(edited - index * 17 * HOUR).toISOString(),
            video: item !== "1",
            notes,
            clips,
          })),
      });
    },
    screenshotUrl: (id) =>
      artwork(Number(id.slice(4)) + 20, shots.find((shot) => shot.id === id)?.picture ?? undefined),
    revealScreenshot: async () => {},
    dragScreenshots: async () => {},
    deleteScreenshots: async (ids) => {
      await wait();
      shots = shots.filter(({ id }) => !ids.includes(id));
      return [];
    },
    clipUrl: (_, clip) => artwork(Number(clip.id.replace(/\D/g, "")) + 40),
    tags: async () =>
      [...new Set([...work.values()].flatMap((found) => found.tags))]
        .filter((tag) => !builtInTags.includes(tag))
        .sort((a, b) => fold(a).localeCompare(fold(b))),
    items: async (ids) =>
      structuredClone(
        ids.flatMap((id) => {
          const found = held.find((item) => item.id === id);
          return found ? [found] : [];
        }),
      ),
    collections: async () => structuredClone(sorted()),
    createCollection: async (name, ids) => {
      await wait();
      const created = {
        id: `c${next++}`,
        name,
        items: ids,
        added: Object.fromEntries(ids.map((item) => [item, new Date().toISOString()])),
      };
      collections.push(created);
      return structuredClone(created);
    },
    updateCollection: async (edited) => {
      await wait();
      const index = collections.findIndex((collection) => collection.id === edited.id);
      if (index < 0) throw new Error("재생목록을 찾을 수 없어요.");
      collections[index] = structuredClone(edited);
      return edited;
    },
    deleteCollection: async (id) => {
      await wait();
      collections = collections.filter((collection) => collection.id !== id);
    },
  };
}
