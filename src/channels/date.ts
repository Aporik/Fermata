import type { Published } from "../desktop/bindings";

type FormattedDate = {
  label: string;
  tooltip: string;
  precision: "exact" | "day" | "approximate" | "unknown";
};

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

/** When it was published in milliseconds, at the start of a day and estimated where YouTube rounds. */
export function publishedTime(published: Published | null): number | undefined {
  if (!published) return undefined;
  if (published.precision === "exact") return Date.parse(published.at);
  if (published.precision === "day") return new Date(`${published.on}T00:00`).getTime();
  const { ago, unit, observed } = published;
  if (unit === "unknown") return undefined;
  const days = { month: 30, year: 365 };
  const span = unit === "month" || unit === "year" ? days[unit] * seconds.day : seconds[unit];
  return Date.parse(observed) - ago * span * 1000;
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
