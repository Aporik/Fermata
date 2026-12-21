import type { Cause, Refusal } from "../desktop/bindings";

/** What a cause tells the person. `other` has only its detail. */
export const reasons: Record<Exclude<Cause, "other">, string> = {
  noDrive: "드라이브가 연결되어 있지 않아요.",
  noFolder: "폴더가 없어요.",
  notAnArchive: "Fermata 아카이브 폴더가 아니에요.",
  anotherArchive: "다른 아카이브가 들어 있어요.",
  newer: "더 새로운 Fermata에서 만든 아카이브예요. 앱을 업데이트하세요.",
  damaged: "archive.json이 손상됐어요.",
  inUse: "다른 Fermata가 쓰고 있어요.",
  notEmpty: "폴더가 비어 있지 않아요.",
  unreadable: "폴더를 읽을 수 없어요.",
};

export function reasonOf(refusal: Pick<Refusal, "cause" | "detail">) {
  return refusal.cause === "other" ? refusal.detail : reasons[refusal.cause];
}

/** The system's own words, where the reason alone does not say what to fix. */
export function detailOf(refusal: Pick<Refusal, "cause" | "detail">) {
  return refusal.cause === "damaged" || refusal.cause === "unreadable" ? refusal.detail : undefined;
}
