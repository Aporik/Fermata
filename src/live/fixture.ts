import type { RecordingDto, TrashEntryDto, TrashedDto } from "../desktop/bindings";
import type { LiveSource } from "./source";

const minute = 60_000;
const day = 86_400_000;

function at(offset: number) {
  return new Date(Date.now() + offset).toISOString();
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
 * Item IDs match the channel fixture. Item 5 kept recording excerpts and item 6 discarded a
 * recording it covered.
 */
function discarded(): { item: string; title: string; trash: TrashedDto[] }[] {
  return [
    {
      item: "5",
      title: "새벽 라디오 · 청취자 사연 모음",
      trash: [trashed("5-rec", "excerpted", 2 * day)],
    },
    { item: "6", title: "첫 단독 공연 실황", trash: [trashed("6-rec", "covered", day)] },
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

/** Pretends to record and promote. Restoring moves only the record. */
export function liveFixture(trash: "some" | "none" | "many" | "fails" = "some"): LiveSource {
  const list = trash === "none" ? [] : discarded();
  if (trash === "many")
    for (let n = 1; n <= 12; n++)
      list.push({
        item: `many-${n}`,
        title: `${n}번째로 지운 방송 다시보기, 제목이 길어 한 줄에 다 들어가지 않는 영상`,
        trash: [trashed(`many-${n}-own`, "requested", (n % 6) * day)],
      });
  let reads = 0;
  const sizes: Record<string, number> = { "5-rec": 2_140_000_000, "6-rec": 1_830_000_000 };
  let orphan: TrashEntryDto | undefined =
    trash === "none"
      ? undefined
      : {
          path: "trash/7f2c9a.mkv",
          size: 120_000_000,
          item: null,
          title: null,
          version: null,
        };
  function entries(): TrashEntryDto[] {
    const discarded = list.flatMap((owner) =>
      owner.trash.map((version) => ({
        path: `trash/${version.version}.mkv`,
        size: sizes[version.version] ?? 640_000_000,
        item: owner.item,
        title: owner.title,
        version,
      })),
    );
    return orphan ? [...discarded, orphan] : discarded;
  }
  function find(item: string) {
    const found = list.findLast((owner) => owner.item === item);
    if (!found) throw new Error("이 영상에는 휴지통에 버린 버전이 없어요.");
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
    trash: async () => {
      if (trash === "fails" && reads++ % 2 === 0) throw new Error("Fixture failure (os error 5)");
      const all = entries();
      return { size: all.reduce((sum, entry) => sum + (entry.size ?? 0), 0), entries: all };
    },
    deleteMedia: async (items) => {
      const free = items.filter((item) => item !== "0");
      for (const item of free)
        list.push({ item, title: item, trash: [trashed(`${item}-own`, "requested", 0)] });
      return {
        deleted: free.map((item) => ({ item, version: `${item}-own` })),
        problem: free.length < items.length ? "the item is being recorded" : null,
      };
    },
    restore: async (item, id) => {
      const owner = find(item);
      if (!owner.trash.some((entry) => entry.version === id))
        throw new Error("휴지통에 없는 버전이에요.");
      owner.trash = owner.trash.filter((entry) => entry.version !== id);
    },
    deleteTrash: async (paths) => {
      for (const owner of list)
        owner.trash = owner.trash.filter((entry) => !paths.includes(`trash/${entry.version}.mkv`));
      if (orphan && paths.includes(orphan.path)) orphan = undefined;
    },
  };
}
