import { fold } from "./fold";

/** The tag the setlist holds. */
export const SINGING = "singing";

/** Names of the built-in tags, which go by their keys elsewhere, in the order they show. */
const names = new Map([
  [SINGING, "노래방송"],
  ["chat", "잡담"],
  ["game", "게임"],
  ["asmr", "ASMR"],
  ["mv", "MV"],
  ["cover", "커버"],
]);

export const builtInTags = [...names.keys()];

export const tagLabel = (tag: string) => names.get(tag) ?? tag;

/** The built-in tag that a typed name means, else the name. */
export function tagNamed(name: string) {
  const typed = fold(name.trim());
  return builtInTags.find((tag) => tag === typed || fold(tagLabel(tag)) === typed) ?? name.trim();
}

const excluded = new Map([
  ["mv", "cover"],
  ["cover", "mv"],
]);

/** The tags after one is put on or taken off, shown until the Archive answers in its order. */
export function withTag(tags: string[], tag: string, on: boolean) {
  const same = (other: string) => fold(other) === fold(tag);
  if (!on) return tags.filter((other) => !same(other));
  const kept = tags.filter((other) => other !== excluded.get(tag));
  return kept.some(same) ? kept : [...kept, tag];
}

/** Each tag once, ignoring case, width, and kana script. */
export function distinct(tags: string[]) {
  const once = new Map<string, string>();
  for (const tag of tags) if (!once.has(fold(tag))) once.set(fold(tag), tag);
  return [...once.values()];
}
