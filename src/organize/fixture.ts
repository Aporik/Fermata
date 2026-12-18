import type { CollectionDto, LibraryItem, UserWorkDto } from "../desktop/bindings";
import { fold } from "./fold";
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
}));

/** Collections, favorites, tags, and notes kept in memory. Edits wait a little, as saving does. */
export function organizeFixture(): OrganizeSource {
  const work = new Map<string, UserWorkDto>([
    [
      "5",
      {
        notes: "0:42 오프닝\n12:34 첫 사연\n1:02:10 마지막 곡, 다시 듣기",
        tags: ["라디오", "사연"],
        favorite: true,
        clips: [
          { id: "clip1", name: "오프닝", version: "preview", start: 42, end: 95 },
          { id: "clip2", name: "첫 사연", version: "preview", start: 754, end: 1012 },
        ],
      },
    ],
    ["1", { notes: "", tags: ["피아노"], favorite: true, clips: [] }],
  ]);
  let collections: CollectionDto[] = [
    { id: "c1", name: "겨울 플레이리스트", items: ["5", "1", "gone", "6"] },
    { id: "c2", name: "다시 볼 공연", items: ["6"] },
  ];
  let next = 3;
  const wait = () => new Promise((resolve) => setTimeout(resolve, 120));
  const of = (item: string) =>
    work.get(item) ?? { notes: "", tags: [], favorite: false, clips: [] };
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
    setTags: (item, tags) =>
      edit(item, (draft) => {
        const seen = new Set<string>();
        draft.tags = tags
          .map((tag) => tag.trim())
          .filter((tag) => tag && !seen.has(fold(tag)) && seen.add(fold(tag)));
      }),
    setFavorite: (item, favorite) => edit(item, (draft) => void (draft.favorite = favorite)),
    saveClip: (item, clip) =>
      edit(item, (draft) => {
        const saved = { ...clip, id: clip.id ?? `clip${next++}` };
        const index = draft.clips.findIndex((found) => found.id === saved.id);
        if (index < 0) draft.clips.push(saved);
        else draft.clips[index] = saved;
      }),
    deleteClip: (item, clip) =>
      edit(item, (draft) => void (draft.clips = draft.clips.filter((found) => found.id !== clip))),
    tags: async () =>
      [...new Set([...work.values()].flatMap((found) => found.tags))].sort((a, b) =>
        fold(a).localeCompare(fold(b)),
      ),
    favorites: async () =>
      structuredClone(items.filter((item) => work.get(item.id)?.favorite === true)),
    items: async (ids) =>
      structuredClone(
        ids.flatMap((id) => {
          const found = items.find((item) => item.id === id);
          return found ? [found] : [];
        }),
      ),
    collections: async () => structuredClone(sorted()),
    createCollection: async (name, ids) => {
      await wait();
      const created = { id: `c${next++}`, name, items: ids };
      collections.push(created);
      return structuredClone(created);
    },
    updateCollection: async (id, name, ids) => {
      await wait();
      const found = collections.find((collection) => collection.id === id);
      if (!found) throw new Error("컬렉션을 찾을 수 없어요.");
      found.name = name;
      found.items = ids;
      return structuredClone(found);
    },
    deleteCollection: async (id) => {
      await wait();
      collections = collections.filter((collection) => collection.id !== id);
    },
  };
}
