import type {
  BatchDto,
  ChannelDetail,
  ChannelItemView,
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  RuleDto,
} from "../desktop/bindings";
import { takesPosts, type PlansSource } from "./plans";

/** Made-up playlists of every linked channel. The last one was never read. */
const playlists: { id: string; name: string; items: string[] | null }[] = [
  { id: "PLfixturesongs", name: "작업실 노래 모음", items: ["1", "2", "4"] },
  { id: "PLfixturelive", name: "라이브 다시 보기", items: ["0", "3", "5", "6"] },
  { id: "PLfixturecover", name: "커버곡", items: null },
];

/** Made-up YouTube names of the linked channels. */
const names: Record<string, string> = {
  UCmoonstudio____________: "달빛 작업실",
  UCmoonradio_____________: "달빛 라디오",
};

/** Keeps rules and batches in memory for the channels that `channels` returns. */
export function plansFixture(
  channels: () => ChannelDetail[],
  /** Saved posts of a channel. */
  posts: (channel: string) => number = () => 0,
): PlansSource {
  const rules = new Map<string, RuleDto[]>();
  const batches = new Map<string, BatchDto[]>();
  let next = 1;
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
    sources: channel.sources,
    rules: structuredClone(rules.get(channel.id) ?? []),
    batches: structuredClone(batches.get(channel.id) ?? []),
  });
  return {
    list: async () =>
      channels()
        .filter((channel) => channel.sources.length)
        .map(plan),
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
    channelName: async (id) => {
      await new Promise((resolve) => setTimeout(resolve, 400));
      return names[id];
    },
    channelPlaylists: async () => {
      await new Promise((resolve) => setTimeout(resolve, 600));
      return playlists.map(({ id, name }) => [id, name]);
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
      throw new Error("일괄 저장이 없어요.");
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
      throw new Error("일괄 저장이 없어요.");
    },
  };
}
