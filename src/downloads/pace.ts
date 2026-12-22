/** How far one part of a job was at a moment. */
interface Point {
  at: number;
  done: number;
}

/** A download speeds up and slows down, so only the last while counts. */
const WINDOW_MS = 30_000;
/** Too few points or too short a time say nothing about what is to come. */
const FEWEST = 3;
const SHORTEST_MS = 3000;
const STALLED_MS = 10_000;

/**
 * Estimates the time left from the progress seen so far. Slow work such as a summary moves a few
 * times a minute, so the last points count however old they are.
 */
export function createPace() {
  const tracks = new Map<string, { part: string; points: Point[] }>();
  return {
    /** Notes that `part` of `key` was `done` far at `at`. */
    note(key: string, part: string, done: number, at: number) {
      const track = tracks.get(key);
      const last = track?.points.at(-1);
      if (!track || !last || track.part !== part || done < last.done) {
        tracks.set(key, { part, points: [{ at, done }] });
        return;
      }
      if (done === last.done) return;
      const recent = track.points.filter((point) => at - point.at <= WINDOW_MS);
      const points = recent.length < FEWEST - 1 ? track.points.slice(1 - FEWEST) : recent;
      track.points = [...points, { at, done }];
    },
    /** Forgets every job but `keys`. */
    keep(keys: ReadonlySet<string>) {
      for (const key of tracks.keys()) if (!keys.has(key)) tracks.delete(key);
    },
    /** Milliseconds until `key` reaches `total`. `undefined` while it stalls or little is known. */
    left(key: string, total: number, now: number): number | undefined {
      const points = tracks.get(key)?.points ?? [];
      const first = points[0];
      const last = points.at(-1);
      if (!first || !last || points.length < FEWEST) return undefined;
      const took = last.at - first.at;
      if (took < SHORTEST_MS) return undefined;
      const since = now - last.at;
      if (since > Math.max(STALLED_MS, (took / (points.length - 1)) * 3)) return undefined;
      const whole = ((total - last.done) * took) / (last.done - first.done);
      return Math.max(0, whole - since);
    },
  };
}

/** Such as `약 6분 남음`. */
export function describeLeft(milliseconds: number) {
  const minutes = Math.round(milliseconds / 60_000);
  if (minutes < 1) return "1분 미만 남음";
  if (minutes < 60) return `약 ${minutes}분 남음`;
  const hours = Math.floor(minutes / 60);
  return minutes % 60 ? `약 ${hours}시간 ${minutes % 60}분 남음` : `약 ${hours}시간 남음`;
}
