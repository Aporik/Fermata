import type { ConditionDto, KindDto, QualityDto, RuleInputDto } from "../desktop/bindings";
import { itemKinds, qualityOf, type ItemKind, type QualityChoice } from "./plans";

/** How much of what a channel already has to save. A number takes that many of the newest. */
export type Past = "none" | "10" | "50" | "100" | "all";

/** What to save of a channel, one line per kind. */
export interface Collecting {
  kinds: Record<ItemKind, { auto: boolean; past: Past; quality: QualityChoice }>;
  posts: boolean;
  playlists: { auto: boolean; ids: string[]; quality: QualityChoice };
}

interface Batch {
  condition: ConditionDto;
  quality: QualityDto;
  recent: number | null;
}

export function nothing(): Collecting {
  const kind = () => ({ auto: false, past: "none" as const, quality: "best" as const });
  return {
    kinds: { videos: kind(), shorts: kind(), live: kind() },
    posts: false,
    playlists: { auto: false, ids: [], quality: "best" },
  };
}

export function takesNew({ kinds, posts, playlists }: Collecting) {
  return (
    posts || (playlists.auto && playlists.ids.length > 0) || itemKinds.some((k) => kinds[k].auto)
  );
}

export function takesPast({ kinds }: Collecting) {
  return itemKinds.some((kind) => kinds[kind].past !== "none");
}

function taking(kinds: KindDto[]): ConditionDto {
  // Empty takes every item kind.
  return { sources: null, kinds: kinds.length === itemKinds.length ? [] : kinds, words: [] };
}

/** `kinds` in groups that save at one quality. */
function byQuality(kinds: ItemKind[], collecting: Collecting) {
  const quality = (kind: ItemKind) => collecting.kinds[kind].quality;
  return [...new Set(kinds.map(quality))].map((shared) => ({
    quality: shared,
    kinds: kinds.filter((kind) => quality(kind) === shared),
  }));
}

/** The channel rules and one-time batches that save what `collecting` asks for. */
export function plansFor(collecting: Collecting): {
  rules: RuleInputDto[];
  batches: Batch[];
} {
  const { kinds, posts, playlists } = collecting;
  const rules: RuleInputDto[] = [];
  const rule = (condition: ConditionDto, quality: QualityChoice) =>
    rules.push({ id: null, condition, action: { kind: "save", quality: qualityOf(quality) } });
  // The first matching rule decides, so a chosen playlist comes before the kinds.
  if (playlists.auto && playlists.ids.length)
    rule({ sources: null, kinds: [], words: [], playlists: [...playlists.ids] }, playlists.quality);
  for (const group of byQuality(
    itemKinds.filter((kind) => kinds[kind].auto),
    collecting,
  ))
    rule(taking(group.kinds), group.quality);
  if (posts) rule(taking(["posts"]), "best");

  const batches: Batch[] = byQuality(
    itemKinds.filter((kind) => kinds[kind].past === "all"),
    collecting,
  ).map((group) => ({
    condition: taking(group.kinds),
    quality: qualityOf(group.quality),
    recent: null,
  }));
  for (const kind of itemKinds) {
    const { past, quality } = kinds[kind];
    if (past === "none" || past === "all") continue;
    // The newest are counted per kind.
    batches.push({
      condition: taking([kind]),
      quality: qualityOf(quality),
      recent: Number(past),
    });
  }
  return { rules, batches };
}
