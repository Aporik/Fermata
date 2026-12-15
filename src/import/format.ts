import type { AttachmentKind, PlanEntry, Published, Unsupported } from "../desktop/bindings";
import type { IconName } from "../ui/components/icon";

const reasons: Record<Unsupported, string> = {
  noMedia: "미디어 없음",
  incomplete: "다운로드 미완료",
  insideArchive: "아카이브 내부",
  unreadable: "읽기 실패",
};

export function skipReason(entry: PlanEntry) {
  const verdict = entry.verdict;
  switch (verdict.kind) {
    case "duplicate":
      return "아카이브에 있는 영상";
    case "duplicateInBatch":
      return "목록 내 중복";
    case "alreadyImported":
      return "이미 가져온 파일";
    case "unsupported":
      return reasons[verdict.reason];
    case "ready":
    case "attach":
      return "제외함";
  }
}

export function fileName(path: string) {
  return path.split(/[\\/]/).pop() ?? path;
}

export function bytes(size: number | null) {
  if (size === null) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let unit = 0;
  while (size >= 1000 && unit < units.length - 1) {
    size /= 1000;
    unit++;
  }
  return size.toFixed(unit ? 1 : 0) + " " + units[unit];
}

const two = (n: number) => String(n).padStart(2, "0");
export function published(value: Published | null) {
  if (!value) return "";
  if (value.precision === "day") return value.on;
  const d = new Date(value.at);
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`;
}

// Keep date-only items on their calendar day and below known times on that day.
export function byPublication(a: PlanEntry, b: PlanEntry) {
  const time =
    a.published?.precision === "exact" && b.published?.precision === "exact"
      ? Date.parse(b.published.at) - Date.parse(a.published.at)
      : published(b.published).localeCompare(published(a.published));
  if (time) return time;
  return a.title.localeCompare(b.title, "ko", { numeric: true }) || a.id - b.id;
}

type Feature = Extract<AttachmentKind, string> | "subtitles";
interface Badge {
  kind: Feature;
  icon: IconName;
  label: string;
}
export const features: Badge[] = [
  { kind: "thumbnail", icon: "capture", label: "썸네일" },
  { kind: "subtitles", icon: "captions", label: "자막" },
  { kind: "live_chat", icon: "comment", label: "실시간 채팅" },
  { kind: "info", icon: "fileText", label: "info.json" },
];
export const sidecars: Badge[] = [
  ...features,
  { kind: "description", icon: "write", label: "설명" },
  { kind: "annotations", icon: "tag", label: "주석" },
];

export function hasFeature(entry: PlanEntry, key: Feature) {
  return entry.sidecars.some(({ kind }) => (typeof kind === "object" ? "subtitles" : kind) === key);
}
