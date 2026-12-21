import type { ClipPlace, ItemId, LibraryItem, ScreenshotDto } from "../desktop/bindings";
import { libraryPlay } from "../player/playlist/entries";
import { playHref } from "../player/playlist/playlist";
import { parseClock } from "../ui/format";

/** Splits a note's line around what may be a time. */
export const TIME = /(\d+(?::\d{2}){1,2})/;

/** The first time a note links to. */
export function firstTime(notes: string): number | undefined {
  for (const part of notes.split(TIME)) {
    const seconds = parseClock(part);
    if (seconds !== undefined) return seconds;
  }
  return undefined;
}

/** Seconds as an address writes them, never in exponent form. */
function at(seconds: number) {
  return `@${seconds < 1e-6 ? 0 : seconds}`;
}

/** Where a clip or a screenshot plays: a version alone in its own seconds, else the item. */
function momentHref(item: ItemId, place: { version: string | null; seconds: number | null }) {
  const alone = place.version === null ? "" : `/version/${place.version}`;
  return `#play/${item}${alone}${at(place.seconds ?? 0)}`;
}

export function clipHref(item: ItemId, place: Pick<ClipPlace, "version" | "start">) {
  return momentHref(item, { version: place.version, seconds: place.start });
}

/** `undefined` where the moment no longer plays. */
export function screenshotHref(shot: ScreenshotDto) {
  return shot.playable ? momentHref(shot.item, shot) : undefined;
}

/**
 * Where Watch opens an item's note, with `메모` open: at `seconds`, else where the item was left.
 * `undefined` where the item does not play.
 */
export function noteHref(item: LibraryItem, seconds: number | undefined) {
  const play = libraryPlay(item);
  return play ? `${playHref(play)}${seconds === undefined ? "" : at(seconds)}/notes` : undefined;
}
