import type {
  BatchDto,
  ChannelDetail,
  ChannelItemView,
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  RuleDto,
} from "../desktop/bindings";
import type { PlansSource } from "./plans";

/** Keeps rules and batches in memory for the channels that `channels` returns. */
export function plansFixture(channels: () => ChannelDetail[]): PlansSource {
  const rules = new Map<string, RuleDto[]>();
  const batches = new Map<string, BatchDto[]>();
  let next = 1;
  const kind = (item: ChannelItemView): KindDto =>
    item.title.includes("#Shorts") ? "shorts" : item.title.includes("라이브") ? "live" : "videos";
  const matches = (condition: ConditionDto, item: ChannelItemView) =>
    (!condition.kinds.length || condition.kinds.includes(kind(item))) &&
    (!condition.words.length ||
      condition.words.some((word) => item.title.toLowerCase().includes(word.toLowerCase())));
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
      const items = find(id).items.filter((item) => matches(condition, item));
      return {
        matched: items.length,
        queueable: items.filter((item) => !item.hasMedia).length,
        items,
      };
    },
    startBatch: async (id, condition, quality) => {
      const total = find(id).items.filter(
        (item) => matches(condition, item) && !item.hasMedia,
      ).length;
      const batch: BatchDto = {
        id: next++,
        condition,
        quality,
        created: new Date().toISOString(),
        total,
        done: 0,
        // The preview cannot write an Archive, so every save fails.
        failed: 0,
        open: total,
      };
      batches.set(id, [batch, ...(batches.get(id) ?? [])]);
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
