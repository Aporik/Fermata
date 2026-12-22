import type { HomeItem, HomeList } from "../desktop/bindings";

export const homeLists = {
  unfinished: "이어보기",
  new: "새 항목",
  saved: "최근 저장",
} satisfies Record<HomeList, string>;

export function homeListHref(list: HomeList) {
  return `#home/${list}`;
}

/** The list that the address `hash` opens as a page of its own. */
export function homeListFromHash(hash: string): HomeList | undefined {
  const name = hash.match(/^#home\/(\w+)$/)?.[1];
  return name !== undefined && Object.hasOwn(homeLists, name) ? (name as HomeList) : undefined;
}

const dayNames = new Intl.DateTimeFormat("ko-KR", { weekday: "short" });

/** The local day of `at` as a heading: today and yesterday by name, a year only when not this. */
function dayLabel(at: Date, now: Date) {
  const midnight = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate());
  const ago = Math.round((midnight(now).getTime() - midnight(at).getTime()) / 86_400_000);
  if (ago === 0) return "오늘";
  if (ago === 1) return "어제";
  const year = at.getFullYear() === now.getFullYear() ? "" : `${at.getFullYear()}년 `;
  return `${year}${at.getMonth() + 1}월 ${at.getDate()}일 (${dayNames.format(at)})`;
}

export interface Day<Row> {
  label: string;
  /** Where the day starts in the whole list. */
  from: number;
  rows: Row[];
}

/** Splits rows that go by `savedAt`, newest first, into local days. */
export function byDay<Row extends Pick<HomeItem, "savedAt">>(
  rows: Row[],
  now = new Date(),
): Day<Row>[] {
  const days: Day<Row>[] = [];
  rows.forEach((row, index) => {
    const label = row.savedAt === null ? "날짜 미상" : dayLabel(new Date(row.savedAt), now);
    const last = days.at(-1);
    if (last?.label === label) last.rows.push(row);
    else days.push({ label, from: index, rows: [row] });
  });
  return days;
}
