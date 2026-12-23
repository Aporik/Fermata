import type { Published } from "../desktop/bindings";

const units = {
  second: "초",
  minute: "분",
  hour: "시간",
  day: "일",
  week: "주",
  month: "개월",
  year: "년",
};
const seconds = { second: 1, minute: 60, hour: 3600, day: 86400, week: 604800 };

function calendar(date: Date) {
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

function clock(date: Date) {
  return [date.getHours(), date.getMinutes()].map((n) => String(n).padStart(2, "0")).join(":");
}

/** The local day and time of a moment. */
export function formatMoment(at: string) {
  const date = new Date(at);
  return `${calendar(date)} ${clock(date)}`;
}

/** The month, and the day when given. Names the year only when it is not this one. */
function short(date: Date, precision: "day" | "month" = "day") {
  const year = date.getFullYear();
  const parts = year === new Date().getFullYear() ? [] : [`${year}년`];
  parts.push(`${date.getMonth() + 1}월`);
  if (precision === "day") parts.push(`${date.getDate()}일`);
  return parts.join(" ");
}

const unknown = { label: "날짜 미상" };

/**
 * A date in short, with the time of an exact one when `timed`, and in the tooltip its time or how
 * it was estimated. An unknown date has no tooltip.
 */
export function formatPublished(
  published: Published | null,
  timed = false,
): { label: string; tooltip?: string } {
  if (!published) return unknown;
  if (published.precision === "day") {
    const [year, month, day] = published.on.split("-").map(Number);
    const date = new Date(year, month - 1, day);
    return { label: short(date), tooltip: calendar(date) };
  }
  if (published.precision === "exact") {
    const date = new Date(published.at);
    const label = timed ? `${short(date)} ${clock(date)}` : short(date);
    return { label, tooltip: formatMoment(published.at) };
  }
  const { ago, unit, observed } = published;
  if (unit === "unknown") return unknown;
  const anchor = new Date(observed);
  const tooltip = `${calendar(anchor)} 기준 약 ${ago}${units[unit]} 전으로 추정`;
  if (unit === "year") return { label: `${anchor.getFullYear() - ago}년`, tooltip };
  if (unit === "month") {
    const month = new Date(anchor.getFullYear(), anchor.getMonth() - ago, 1);
    return { label: short(month, "month"), tooltip };
  }
  return { label: short(new Date(anchor.getTime() - ago * seconds[unit] * 1000)), tooltip };
}
