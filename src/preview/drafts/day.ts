const day = new Intl.DateTimeFormat("ko-KR", { month: "long", day: "numeric", timeZone: "UTC" });

/** Month and day. Fixtures stay within one year. */
export const formatDay = (isoDate: string) => day.format(new Date(isoDate));

/** Month, day, and time of a local time such as `2026-12-14T20:00`. */
export const formatTime = (isoTime: string) =>
  `${formatDay(isoTime.slice(0, 10))} ${isoTime.slice(11)}`;
