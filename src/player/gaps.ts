/** A stretch of the bar, in seconds. */
interface Span {
  start: number;
  end: number;
}

/** A stretch of the bar where nothing plays. */
export interface Gap extends Span {
  /** Before the first piece, between two, or after the last. */
  at: "start" | "middle" | "end";
  /** Where a move back into the gap lands: shortly before the previous piece ends. */
  back: number;
}

/** Which playable second a seek into a gap takes. */
export type Toward = "nearest" | "back" | "forward";

/** Shorter holes are seams between files, which the player crosses on its own. */
const SHOWN = 1;
/** How long a move back plays of the piece before a gap. */
const BACK_SLACK = 1;

/** Every stretch of `bar` of at least a second that none of `pieces`, sorted by start, covers. */
export function gapsOf(pieces: readonly Span[], bar: Span): Gap[] {
  const gaps: Gap[] = [];
  let covered = bar.start;
  let previous: Span | undefined;
  for (const piece of pieces) {
    const start = Math.min(piece.start, bar.end);
    if (start - covered >= SHOWN)
      gaps.push(
        previous
          ? { start: covered, end: start, at: "middle", back: backOf(previous) }
          : { start: covered, end: start, at: "start", back: start },
      );
    if (piece.end > covered) {
      covered = piece.end;
      previous = piece;
    }
  }
  if (previous && bar.end - covered >= SHOWN)
    gaps.push({ start: covered, end: bar.end, at: "end", back: backOf(previous) });
  return gaps;
}

/** The gap `seconds` falls in. */
export function gapAt(gaps: readonly Gap[], seconds: number): Gap | undefined {
  return gaps.find((gap) => gap.start <= seconds && seconds < gap.end);
}

/**
 * Where a seek to `seconds` lands when it falls in a gap, else `undefined`. A gap before the first
 * piece always lands on its start, and one after the last on its end, where playback ends.
 */
export function snap(gaps: readonly Gap[], seconds: number, toward: Toward): number | undefined {
  const gap = gapAt(gaps, seconds);
  if (!gap) return undefined;
  switch (gap.at) {
    case "start":
      return gap.end;
    case "end":
      return toward === "back" ? gap.back : gap.start;
    case "middle":
      if (toward === "back") return gap.back;
      if (toward === "forward") return gap.end;
      return seconds - gap.start < gap.end - seconds ? gap.back : gap.end;
    default: {
      const _exhaustive: never = gap.at;
      return _exhaustive;
    }
  }
}

function backOf(piece: Span): number {
  return Math.max(piece.end - BACK_SLACK, piece.start);
}
