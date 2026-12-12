const day = new Intl.DateTimeFormat("ko-KR", { month: "long", day: "numeric", timeZone: "UTC" });

/** Month and day. Fixtures stay within one year. */
export const formatDay = (isoDate: string) => day.format(new Date(isoDate));
