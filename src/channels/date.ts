import type { ChannelItemView, Published } from "../desktop/bindings";

type FormattedDate = {
  label: string;
  tooltip: string;
} & (
  | { precision: "exact"; day: string; time: string }
  | { precision: "day" | "approximate" | "unknown" }
);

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

export function formatPublished(published: Published | null): FormattedDate {
  if (!published) {
    return { label: "날짜 미상", precision: "unknown", tooltip: "게시 날짜 정보가 없어요." };
  }
  const { precision } = published;
  if (precision === "day") {
    const [year, month, day] = published.on.split("-").map(Number);
    return {
      label: `${year}. ${month}. ${day}.`,
      precision,
      tooltip: "게시 날짜 확인됨 (시각 정보 없음)",
    };
  }
  if (precision === "exact") {
    const date = new Date(published.at);
    const day = calendar(date);
    const time = [date.getHours(), date.getMinutes()]
      .map((n) => String(n).padStart(2, "0"))
      .join(":");
    return {
      label: `${day} ${time}`,
      day,
      time,
      precision,
      tooltip: "게시 날짜와 시각 확인됨 (현지 시각)",
    };
  }
  const { ago, unit, observed } = published;
  if (unit === "unknown") return formatPublished(null);
  const anchor = new Date(observed);
  let label: string;
  if (unit === "year") label = `${anchor.getFullYear() - ago}년경`;
  else if (unit === "month") {
    const month = new Date(anchor.getFullYear(), anchor.getMonth() - ago, 1);
    label = `${month.getFullYear()}년 ${month.getMonth() + 1}월경`;
  } else label = calendar(new Date(anchor.getTime() - ago * seconds[unit] * 1000)) + "경";
  return {
    label,
    precision,
    tooltip: `${calendar(anchor)} 기준 약 ${ago}${units[unit]} 전으로 추정`,
  };
}

export function groupItemsByDate(items: readonly ChannelItemView[]) {
  const groups: { label: string; items: ChannelItemView[] }[] = [];
  for (const item of items) {
    const date = formatPublished(item.published);
    const label = date.precision === "exact" ? date.day : date.label;
    const last = groups.at(-1);
    if (last?.label === label) last.items.push(item);
    else groups.push({ label, items: [item] });
  }
  return groups;
}
