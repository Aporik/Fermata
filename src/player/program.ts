import type { ClockSpan, ItemId, Playable, ProgramDto, SourceDto } from "../desktop/bindings";
import type { Tone } from "../ui/components/status";
import type { Piece } from "./deck";
import type { Program } from "./player";
import type { PlayerSource } from "./source";

/** Colored as the cards' bar colors them. */
const tones = { vod: "neutral", recording: "live" } satisfies Record<SourceDto, Tone>;

/** A piece of a live item's bar, and where it falls on the broadcast clock. */
type LivePiece = Piece & { tone: Tone; broadcast: number };

export interface LiveProgram extends Program {
  pieces: LivePiece[];
}

/** A live item's bar, with each version read from the media scheme. */
export function liveProgram(
  item: ItemId,
  program: ProgramDto,
  source: Pick<PlayerSource, "mediaUrl">,
): LiveProgram {
  return {
    length: program.length ?? 0,
    pieces: program.pieces.map((piece) => ({
      start: piece.start ?? 0,
      end: piece.end ?? 0,
      picture: source.mediaUrl(item, piece.version),
      at: piece.at ?? 0,
      sound: piece.sound
        ? { src: source.mediaUrl(item, piece.sound.version), at: piece.sound.at ?? 0 }
        : undefined,
      tone: tones[piece.source],
      broadcast: piece.broadcast ?? piece.start ?? 0,
    })),
  };
}

/**
 * Where `seconds` of the online video fall on the clock of its `saved` item. The save holds the
 * video as it plays online, but on a live item other files can come before it on the bar.
 */
export function barSeconds(saved: Pick<Playable, "program" | "version">, seconds: number): number {
  const pieces = saved.program?.pieces.filter((piece) => piece.version === saved.version) ?? [];
  const from = (piece: (typeof pieces)[number]) => piece.at ?? 0;
  const piece = pieces.findLast((found) => from(found) <= seconds) ?? pieces[0];
  if (!piece) return seconds;
  const start = piece.start ?? 0;
  return Math.min(start + Math.max(seconds - from(piece), 0), piece.end ?? Infinity);
}

/** Where seconds on the bar fall on the broadcast clock, as chat reads it. */
export function chatMap(program: LiveProgram): ClockSpan[] {
  return program.pieces.map((piece) => ({
    at: Math.round(piece.start * 1000),
    broadcast: Math.round(piece.broadcast * 1000),
  }));
}
