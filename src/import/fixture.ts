import type {
  ImportLibrary,
  ImportPlan,
  ImportStatus,
  PlanEntry,
  Target,
} from "../desktop/bindings";
import { includesEntry, targetKey } from "./plan";
import type { ImportSource } from "./import-source";

/** How the fixture's imports end. `stalls` holds each entry at 40% until it is cancelled. */
type Ending = "done" | "stalls" | "fails";

const folder = "C:\\Users\\Creator\\Videos\\";

const sample = (): ImportLibrary => ({
  archive: "D:\\Fermata Archive",
  channels: [
    {
      id: "channel-1",
      name: "느린오후 녹음실",
      items: [
        { id: "item-1", title: "2019 봄 공연 실황", media: "video", missing: false },
        { id: "item-2", title: "새벽 라디오 12회", media: "audio", missing: false },
        { id: "item-3", title: "새벽 라디오 13회", media: null, missing: false },
      ],
    },
  ],
  missingTool: null,
});

function entry(id: number, file: string, verdict: PlanEntry["verdict"]): PlanEntry {
  const youtubeId = file.match(/\[([\w-]{11})\]/)?.[1] ?? null;
  return {
    id,
    media: folder + file,
    sidecars: youtubeId
      ? [
          { path: `${folder}${file.replace(/\.\w+$/, "")}.info.json`, kind: "info" },
          { path: `${folder}${file.replace(/\.\w+$/, "")}.webp`, kind: "thumbnail" },
        ]
      : [],
    title: file.replace(/( \[[\w-]{11}\])?\.\w+$/, "").replace(/^.*\\/, ""),
    youtubeId,
    published: youtubeId ? { precision: "day", on: "2021-12-24" } : null,
    size: 48_000_000 + id * 1_000_000,
    excluded: false,
    verdict,
  };
}

const walk: Target = {
  kind: "new",
  name: "주말 산책",
  source: { provider: "youtube", id: "UCxxxxxxxxxxxxxxxxxxxxxx" },
};

function series(first: number, count: number, title: string) {
  return Array.from({ length: count }, (_, i) => {
    const id = first + i;
    const item = entry(id, `${title} ${i + 1}회 [${String(id).padStart(11, "0")}].mkv`, {
      kind: "ready",
    });
    item.published = {
      precision: "exact",
      at: new Date(Date.UTC(2025, 7, 22 - Math.floor(i / 2), i % 2 ? 18 : 5, 20)).toISOString(),
    };
    const base = item.media.slice(0, -4);
    if (i % 5 === 0) item.sidecars.pop();
    if (i % 3 !== 0) item.sidecars.push({ kind: { subtitles: "ko" }, path: base + ".ko.vtt" });
    if (i % 2 === 0) item.sidecars.push({ kind: "live_chat", path: base + ".live_chat.json" });
    return item;
  });
}

function plan(empty: boolean): ImportPlan {
  const result: ImportPlan = {
    groups: [
      {
        target: { kind: "existing", channel: "channel-1" },
        entries: [
          ...series(10, 24, "우리의 작은 음악회"),
          entry(0, "2021 겨울 공연 [aaaaaaaaaaa].mkv", { kind: "ready" }),
          entry(1, "새벽 라디오 13회 [bbbbbbbbbbb].webm", { kind: "attach", item: "item-3" }),
          entry(4, "2019 봄 공연 실황 [ddddddddddd].mkv", { kind: "duplicate", item: "item-1" }),
        ],
      },
      {
        target: walk,
        entries: [
          ...series(40, 16, "골목을 걷다"),
          entry(2, "산책 1 [ccccccccccc].mp4", { kind: "ready" }),
          entry(3, "복사본\\산책 1 [ccccccccccc].mp4", { kind: "duplicateInBatch", first: 2 }),
        ],
      },
      {
        target: {
          kind: "new",
          name: "밤의 도서관",
          source: { provider: "youtube", id: "UCyyyyyyyyyyyyyyyyyyyyyy" },
        },
        entries: series(60, 12, "잠들기 전 읽는 책"),
      },
      {
        target: { kind: "unassigned" },
        entries: [
          entry(5, "가족 여행.mp4", { kind: "ready" }),
          entry(8, "여름 바다에서.mov", { kind: "ready" }),
          entry(9, "첫 번째 합주 녹음.wav", { kind: "ready" }),
          entry(6, "녹음 메모.m4a", { kind: "alreadyImported", item: "item-2" }),
          entry(7, "받는 중.mp4.part", { kind: "unsupported", reason: "incomplete" }),
        ],
      },
    ],
    orphans: [{ path: `${folder}산책 2 [eeeeeeeeeee].info.json`, kind: "info" }],
  };
  if (empty) {
    const first = result.groups[0];
    first.target = { kind: "new", name: "느린오후 녹음실", source: null };
    first.entries = first.entries.filter((e) => e.verdict.kind === "ready");
    result.groups = result.groups.map((group) => ({
      ...group,
      entries: group.entries.filter((e) => e.verdict.kind !== "alreadyImported"),
    }));
  }
  return result;
}

export const importFixtures: Record<string, () => ImportSource> = {
  import: () => fixture(sample(), "done"),
  "import-empty": () => fixture({ ...sample(), channels: [] }, "done"),
  "import-missing-tool": () =>
    fixture({ ...sample(), missingTool: "ffmpeg was not found in PATH" }, "done"),
  "import-stalls": () => fixture(sample(), "stalls"),
  "import-fails": () => fixture(sample(), "fails"),
};

/** Mirrors `ImportPlan::move_entries` in fermata-core. */
function move(plan: ImportPlan, ids: number[], target: Target): ImportPlan {
  const moved: PlanEntry[] = [];
  const groups = plan.groups.map((group) => ({
    target: group.target,
    entries: group.entries.filter((entry) => {
      const moves = ids.includes(entry.id) && entry.verdict.kind !== "attach";
      if (moves) moved.push(entry);
      return !moves;
    }),
  }));
  for (const entry of moved) {
    const group = groups.find((group) => targetKey(group.target) === targetKey(target));
    if (group) {
      group.entries.push(entry);
      continue;
    }
    const unassigned = groups.findIndex((group) => group.target.kind === "unassigned");
    groups.splice(unassigned < 0 ? groups.length : unassigned, 0, { target, entries: [entry] });
  }
  return { ...plan, groups: groups.filter((group) => group.entries.length > 0) };
}

function fixture(library: ImportLibrary, ending: Ending): ImportSource {
  let batches = 0;
  const cancelledBatches = new Set<number>();
  const cancelledEntries = new Set<number>();
  return {
    library: async () => structuredClone(library),
    pick: async (wholeFolder) => [wholeFolder ? folder : `${folder}가족 여행.mp4`],
    plan: (paths, onFound) => {
      const result = plan(!library.channels.length);
      if (paths[0] !== folder) {
        result.groups = [
          {
            target: { kind: "unassigned" },
            entries: [entry(5, "가족 여행.mp4", { kind: "ready" })],
          },
        ];
        result.orphans = [];
      }
      const found = result.groups.flatMap((group) =>
        group.entries.map((entry) => ({ kind: "entry" as const, target: group.target, entry })),
      );
      for (const sidecar of result.orphans) onFound({ kind: "orphan", sidecar });
      return new Promise((resolve) => {
        const timer = setInterval(() => {
          const next = found.shift();
          if (next) return onFound(next);
          clearInterval(timer);
          resolve(result);
        }, 32);
      });
    },
    setExcluded: async (plan, ids, excluded) => ({
      ...plan,
      groups: plan.groups.map((group) => ({
        ...group,
        entries: group.entries.map((e) => (ids.includes(e.id) ? { ...e, excluded } : e)),
      })),
    }),
    move: async (plan, ids, target) => move(plan, ids, target),
    open: async () => {},
    cancel: async (batch, entry) => {
      if (entry === null) cancelledBatches.add(batch);
      else cancelledEntries.add(entry);
    },
    start: async (plan, onStatus) => {
      if (plan.groups.some((g) => g.target.kind === "unassigned" && g.entries.some(includesEntry)))
        throw new Error("Unassigned entries");
      cancelledEntries.clear();
      const batch = ++batches;
      const jobs = plan.groups
        .filter((group) => group.target.kind !== "unassigned")
        .flatMap((group) => group.entries.filter(includesEntry).map((entry) => ({ entry, group })));
      const report = (entry: number, status: ImportStatus) => onStatus({ entry, status });
      for (const { entry } of jobs) report(entry.id, { state: "queued" });
      void (async () => {
        for (const { entry, group } of jobs) {
          await run(entry, group.target, batch, report);
        }
      })();
      return batch;
    },
  };

  async function run(
    entry: PlanEntry,
    target: Target,
    batch: number,
    report: (entry: number, status: ImportStatus) => void,
  ) {
    const stopped = () => cancelledEntries.has(entry.id) || cancelledBatches.has(batch);
    const tick = () =>
      new Promise((resolve) => setTimeout(resolve, ending === "stalls" ? 180 : 24));
    if (stopped()) return report(entry.id, { state: "cancelled" });
    report(entry.id, { state: "probing" });
    await tick();
    if (stopped()) return report(entry.id, { state: "cancelled" });
    if (ending === "fails") {
      return report(entry.id, {
        state: "failed",
        reason: "unsupported",
        detail: `${entry.media} has no audio or video that Fermata can import`,
      });
    }
    for (const percent of [0, 20, 40, 60, 80, 100]) {
      while (ending === "stalls" && percent === 60 && !stopped()) await tick();
      if (stopped()) return report(entry.id, { state: "cancelled" });
      report(entry.id, { state: "copying", positionMs: percent * 600, durationMs: 60_000 });
      await tick();
    }
    report(entry.id, { state: "publishing" });
    await tick();
    const item = entry.verdict.kind === "attach" ? entry.verdict.item : `new-${batch}-${entry.id}`;
    if (entry.verdict.kind !== "attach") {
      let channel = library.channels.find(
        (channel) => target.kind === "existing" && channel.id === target.channel,
      );
      if (!channel && target.kind === "new") {
        channel = library.channels.find((channel) => channel.name === target.name);
        if (!channel) {
          channel = { id: `channel-${library.channels.length + 1}`, name: target.name, items: [] };
          library.channels.push(channel);
        }
      }
      channel?.items.push({ id: item, title: entry.title, media: "video", missing: false });
    } else {
      for (const channel of library.channels) {
        for (const known of channel.items) if (known.id === item) known.media = "video";
      }
    }
    report(entry.id, { state: "done", item });
  }
}
