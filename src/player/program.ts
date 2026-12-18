import type { ItemId, ProgramDto, SourceDto } from "../desktop/bindings";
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

/** Broadcast seconds at `seconds` on the bar: in the piece that holds it, or the last before. */
export function broadcastAt(program: LiveProgram, seconds: number): number {
  let found = program.pieces[0];
  for (const piece of program.pieces) {
    if (piece.start > seconds) break;
    found = piece;
  }
  return found ? found.broadcast + seconds - found.start : seconds;
}
