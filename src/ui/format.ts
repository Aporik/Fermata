const dateFormat = new Intl.DateTimeFormat("ko-KR", { dateStyle: "long", timeZone: "UTC" });

export function formatDate(isoDate: string) {
  return dateFormat.format(new Date(isoDate));
}

const today = new Intl.DateTimeFormat("ko-KR", { timeStyle: "short" });
const thisYear = new Intl.DateTimeFormat("ko-KR", {
  month: "long",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
});
const another = new Intl.DateTimeFormat("ko-KR", { dateStyle: "long", timeStyle: "short" });

/** A moment such as `오후 3:20`, with its date on any day but today and its year in any but this. */
export function formatWhen(at: string) {
  const date = new Date(at);
  const now = new Date();
  if (date.toDateString() === now.toDateString()) return today.format(date);
  return (date.getFullYear() === now.getFullYear() ? thisYear : another).format(date);
}

export function formatDuration(totalSeconds: number) {
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  return hours > 0 ? `${hours}시간 ${minutes}분` : `${minutes}분`;
}

/** Reads `3:07` or `1:10:05`. Anything else gives `undefined`. */
export function parseClock(text: string) {
  const match = /^(?:(\d+):)?([0-5]?\d):([0-5]\d)$/.exec(text.trim());
  if (!match) return undefined;
  const [, hours = "0", minutes, seconds] = match;
  return Number(hours) * 3600 + Number(minutes) * 60 + Number(seconds);
}

/** The length as a player shows it, such as `3:07` or `1:10:05`. */
export function formatClock(totalSeconds: number) {
  const whole = Math.floor(totalSeconds);
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  const seconds = String(whole % 60).padStart(2, "0");
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`
    : `${minutes}:${seconds}`;
}

const whole = new Intl.NumberFormat("ko-KR");

/** A count in full, such as `1,284`. */
export function formatWhole(count: number) {
  return whole.format(count);
}

const compact = new Intl.NumberFormat("ko-KR", { notation: "compact", maximumFractionDigits: 1 });

/** A rounded count, such as `1.2천`. */
export function formatCount(count: number) {
  return compact.format(count);
}

const units = { "": 1, K: 1e3, M: 1e6, B: 1e9 };

/** The total of a poll in Korean, from YouTube's text such as `1.2K votes`. Other text stays as is. */
export function formatVotes(total: string) {
  const found = /^(\d{1,3}(?:,\d{3})+|\d+(?:\.\d+)?)([KMB]?) votes?$/.exec(total.trim());
  if (!found) return total;
  const [, number, unit] = found;
  const count = Number(number!.replaceAll(",", "")) * units[unit as keyof typeof units];
  return `${formatCount(count)}표`;
}
