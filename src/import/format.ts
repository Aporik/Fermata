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

const gigabytes = (size: number) => (size / 1e9).toFixed(2);

/** A model's download, as precise as the pages that offer it. */
export const modelSize = (size: number) => gigabytes(size) + " GB";

/** How much of a model's download arrived, in the unit of `modelSize`. */
export const modelReceived = (size: number, percent: number) => gigabytes((size * percent) / 100);

const two = (n: number) => String(n).padStart(2, "0");
const units = {
  second: "초",
  minute: "분",
  hour: "시간",
  day: "일",
  week: "주",
  month: "개월",
  year: "년",
};

const seconds = {
  second: 1,
  minute: 60,
  hour: 3600,
  day: 86400,
  week: 604800,
  month: 2592000,
  year: 31536000,
};

function localDay(d: Date) {
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

export function published(value: Published | null) {
  if (!value) return "";
  if (value.precision === "day") return value.on;
  if (value.precision === "approximate") {
    if (value.unit === "unknown") return "";
    return `${localDay(new Date(value.observed))} 기준 약 ${value.ago}${units[value.unit]} 전`;
  }
  const d = new Date(value.at);
  return `${localDay(d)} ${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`;
}

export function publicationTime(value: Published | null) {
  if (!value) return Number.NEGATIVE_INFINITY;
  if (value.precision === "exact") return Date.parse(value.at);
  if (value.precision === "day") return Date.parse(value.on);
  if (value.unit === "unknown") return Number.NEGATIVE_INFINITY;
  return Date.parse(value.observed) - (value.ago + 0.5) * seconds[value.unit] * 1000;
}

/** An entry with its `publicationTime`, so that a sort parses each date once. */
interface Dated {
  entry: PlanEntry;
  time: number;
}

// `localeCompare` with options builds a collator on each call.
const titles = new Intl.Collator("ko", { numeric: true });

export function byPublication({ entry: a, time: left }: Dated, { entry: b, time: right }: Dated) {
  // Two missing dates are both -Infinity, whose difference is NaN.
  if (left !== right) return left < right ? 1 : -1;
  // Known times precede date-only entries at midnight.
  const dayFirst =
    Number(a.published?.precision === "day") - Number(b.published?.precision === "day");
  return dayFirst || titles.compare(a.title, b.title) || a.id - b.id;
}

export function mediaIcon(path: string): IconName {
  return /\.(wav|mp3|flac|mka|m4a|aac|opus|ogg|aiff)$/i.test(path) ? "music" : "film";
}
