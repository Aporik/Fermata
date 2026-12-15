import type { PlanEntry, Published, Unsupported } from "../desktop/bindings";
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

export function bytes(size: number) {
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
  const key = (value: Published | null) =>
    value?.precision === "exact" ? value.at.replace(/Z$/, "") : (value?.on ?? "");
  const left = key(a.published);
  const right = key(b.published);
  if (left !== right) return left < right ? 1 : -1;
  return a.title.localeCompare(b.title, "ko", { numeric: true }) || a.id - b.id;
}

export function mediaIcon(path: string): IconName {
  return /\.(wav|mp3|flac|mka|m4a|aac|opus|ogg|aiff)$/i.test(path) ? "music" : "film";
}
