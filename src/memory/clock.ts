import type { Playable, VersionId } from "../desktop/bindings";

/** A stretch of the item's clock and the file whose sound plays it. */
export interface Span {
  start: number;
  end: number;
  version: VersionId;
  /** Seconds into the file at `start`. */
  at: number;
}

/** What sounds along the item's clock, in order. A lone version plays on its own clock. */
export function spansOf(playable: Pick<Playable, "program" | "version">): Span[] {
  if (playable.program)
    return playable.program.pieces.map((piece) => {
      // An excerpt over a silent stretch of the picture has the sound.
      const sound = piece.sound ?? piece;
      return {
        start: piece.start ?? 0,
        end: piece.end ?? 0,
        version: sound.version,
        at: sound.at ?? 0,
      };
    });
  if (playable.version === null) return [];
  return [{ start: 0, end: Infinity, version: playable.version, at: 0 }];
}

/**
 * What plays at `seconds` on the item's clock, and how far into its file. Where nothing was
 * recorded, the next stretch from its start. `undefined` past the last one.
 */
export function soundAt(spans: Span[], seconds: number) {
  const index = spans.findIndex(({ end }) => end > seconds);
  const span = spans[index];
  if (!span) return undefined;
  return { index, span, file: span.at + Math.max(seconds - span.start, 0) };
}
