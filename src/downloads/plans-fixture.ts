import type {
  BatchDto,
  ChannelDetail,
  ChannelItemView,
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  LinkedSourceDto,
  RuleDto,
  SourceId,
} from "../desktop/bindings";
import { takesPosts, type PlansSource } from "./plans";

/** Made-up playlists of every linked channel. The last one was never read. */
const playlists: { id: string; name: string; items: string[] | null }[] = [
  { id: "PLfixturesongs", name: "작업실 노래 모음", items: ["1", "2", "4"] },
  { id: "PLfixturelive", name: "라이브 다시 보기", items: ["0", "3", "5", "6"] },
  {
    id: "PLfixturelong",
    name: "달빛 작업실 겨울 합동 공연 전체 다시보기 ／ Moonlight Studio Winter Relay Complete Archive 2026",
    items: ["1"],
  },
  { id: "PLfixturecover", name: "커버곡", items: null },
];

/** Keeps rules and batches in memory for the channels that `channels` returns. */
export function plansFixture(
  channels: () => ChannelDetail[],
  /** Saved posts of a channel. */
  posts: (channel: string) => number = () => 0,
  /** A source with what YouTube calls it. */
  link: (source: SourceId) => LinkedSourceDto = (source) => ({ source, name: null, handle: null }),
  /** Rules and batches that a channel starts with. */
  start: { channel: string; rules: RuleDto[]; batches: BatchDto[] }[] = [],
): PlansSource {
  const rules = new Map(start.map(({ channel, rules }) => [channel, rules]));
  const batches = new Map(start.map(({ channel, batches }) => [channel, batches]));
  let next = 100;
  /** Whether the Playlists tab was read, which keeps what it listed. */
  let read = false;
  const listed = () =>
    playlists.map(({ id, name, items }) => ({
      id,
      name,
      videos: items?.length ?? null,
      image: items === null ? null : id,
    }));
  const kind = (item: ChannelItemView): KindDto => item.tab;
  const matches = (condition: ConditionDto, item: ChannelItemView) =>
    (!condition.kinds.length || condition.kinds.includes(kind(item))) &&
    (!condition.words.length ||
      condition.words.some((word) => item.title.toLowerCase().includes(word.toLowerCase())));
  const taken = (channel: ChannelDetail, condition: ConditionDto) => {
    if (!condition.playlists?.length)
      return channel.items.filter((item) => matches(condition, item));
    const listed = new Set(
      playlists
        .filter((playlist) => condition.playlists?.includes(playlist.id))
        .flatMap((playlist) => playlist.items ?? []),
    );
    return channel.items.filter(
      (item) => listed.has(item.id) && matches({ ...condition, kinds: [] }, item),
    );
  };
  const find = (id: string) => {
    const channel = channels().find((c) => c.id === id);
    if (!channel) throw new Error("채널을 찾을 수 없어요.");
    return channel;
  };
  const plan = (channel: ChannelDetail): ChannelPlanDto => ({
    id: channel.id,
    name: channel.name,
    sources: channel.sources.map(link),
    rules: structuredClone(rules.get(channel.id) ?? []),
    batches: structuredClone(batches.get(channel.id) ?? []),
  });
  return {
    plan: async (id) => {
      const channel = channels().find((c) => c.id === id);
      return channel?.sources.length ? plan(channel) : null;
    },
    setRules: async (id, list) => {
      rules.set(
        id,
        list.map((rule) => ({ ...rule, id: rule.id ?? next++ })),
      );
      return plan(find(id));
    },
    preview: async (id, condition) => {
      const items = taken(find(id), condition);
      // A video of a read playlist without an item counts, as one that a batch would add.
      const unregistered = playlists.some(
        (playlist) => playlist.items && condition.playlists?.includes(playlist.id),
      )
        ? 2
        : 0;
      return {
        matched: items.length + unregistered,
        queueable: items.filter((item) => !item.hasMedia).length + unregistered,
        items,
        posts: takesPosts(condition) ? posts(id) : null,
        playlists: (condition.playlists ?? []).map((playlist) => {
          const known = playlists.find((other) => other.id === playlist);
          return { id: playlist, name: known?.items ? known.name : null, read: !!known?.items };
        }),
      };
    },
    savedChannelPlaylists: async () => (read ? listed() : null),
    channelPlaylists: async () => {
      await new Promise((resolve) => setTimeout(resolve, 600));
      read = true;
      return listed();
    },
    channelPlaylistImage: (id) => {
      const hue = (playlists.findIndex((playlist) => playlist.id === id) * 67) % 360;
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="480" height="270"><rect width="480" height="270" fill="hsl(${hue},40%,45%)"/></svg>`;
      return "data:image/svg+xml," + encodeURIComponent(svg);
    },
    startBatches: async (id, starting) => {
      for (const { condition, quality, recent } of starting) {
        const total = taken(find(id), condition)
          .slice(0, recent ?? undefined)
          .filter((item) => !item.hasMedia).length;
        if (!total && !takesPosts(condition)) continue;
        const batch: BatchDto = {
          id: next++,
          condition,
          quality,
          total,
          done: 0,
          // The preview cannot write an Archive, so every save fails.
          failed: 0,
          open: total,
          reading: false,
          unread: 0,
        };
        batches.set(id, [batch, ...(batches.get(id) ?? [])]);
      }
      return plan(find(id));
    },
    stopBatch: async (batchId) => {
      for (const [id, list] of batches)
        for (const batch of list)
          if (batch.id === batchId) {
            batch.failed += batch.open;
            batch.open = 0;
            return plan(find(id));
          }
      throw new Error("일괄 다운로드가 없어요.");
    },
    removeBatch: async (batchId) => {
      for (const [id, list] of batches)
        if (list.some((batch) => batch.id === batchId)) {
          batches.set(
            id,
            list.filter((batch) => batch.id !== batchId),
          );
          return plan(find(id));
        }
      throw new Error("일괄 다운로드가 없어요.");
    },
  };
}

const words = [
  "노래방송",
  "karaoke",
  "앙코르 라이브",
  "신곡 발표회 무대 뒤 이야기",
  "커버곡",
  "Midnight Acoustic Session",
  "생일 기념 라이브",
  "합동 공연",
];

/** Conditions from the longest to the shortest. The first two take only items of `source`. */
export function longPlans(channel: string, source: SourceId) {
  const best = { kind: "best" } as const;
  const conditions: ConditionDto[] = [
    { sources: [source], kinds: ["videos", "shorts", "live", "posts"], words },
    { sources: [source], kinds: ["live"], words: words.slice(0, 1) },
    // One word that nothing can break.
    { sources: null, kinds: ["live"], words: ["TheMidnightGlassworksKaraokeArchive".repeat(3)] },
    { sources: null, kinds: ["posts"], words: [] },
  ];
  return {
    channel,
    rules: conditions.map((condition, index): RuleDto => ({
      id: index + 1,
      condition,
      action: index === 1 ? { kind: "skip" } : { kind: "save", quality: best },
    })),
    batches: [
      { id: 11, condition: conditions[0], total: 1284, done: 311, failed: 27, open: 946 },
      { id: 12, condition: conditions[0], total: 1284, done: 1257, failed: 27, open: 0 },
      { id: 13, condition: conditions[3], total: 1, done: 1, failed: 0, open: 0 },
      { id: 14, condition: conditions[1], total: 0, done: 0, failed: 0, open: 0, reading: true },
      { id: 15, condition: conditions[1], total: 3, done: 3, failed: 0, open: 0, unread: 1 },
    ].map((batch): BatchDto => ({ reading: false, unread: 0, ...batch, quality: best })),
  };
}
