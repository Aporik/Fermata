import { TIME } from "../organize/moments";
import timed from "../organize/timed-text.module.css";
import { parseClock } from "../ui/format";
import styles from "./notes.module.css";
import type { Note } from "./view";

/** Lines a card shows, as `--lines` in the CSS says, and one more that tells it was cut. */
const LINES = 12 + 1;
/** More than that many lines hold at the widest a card gets. */
const LETTERS = 1500;

/** What a card holds of a note, which its last line then cuts. */
export function excerptOf(text: string) {
  return text.split("\n").slice(0, LINES).join("\n").slice(0, LETTERS);
}

/** Everything of a card but its text: the space around it and the row of its video. */
const AROUND = 14 + 12 + 34 + 12;

/**
 * How tall the card of each note is at a width. The text is set once in a hidden place, all notes
 * together, and remembered until the width changes. `forget` measures again.
 */
export function createNoteHeights(ruler: () => HTMLElement) {
  let width = 0;
  const known = new Map<string, number>();

  function heightsOf(notes: Note[], wanted: number) {
    if (wanted !== width) known.clear();
    width = wanted;
    const fresh = [...new Set(notes.map(({ text }) => text))].filter((text) => !known.has(text));
    if (fresh.length) {
      const place = ruler();
      place.style.width = `${width}px`;
      place.replaceChildren(
        ...fresh.map((text) => {
          const block = document.createElement("div");
          block.className = styles.text;
          for (const part of excerptOf(text).split(TIME)) {
            const time =
              parseClock(part) === undefined ? undefined : document.createElement("button");
            if (time) {
              time.className = timed.time;
              time.textContent = part;
            }
            block.append(time ?? part);
          }
          return block;
        }),
      );
      for (const [index, text] of fresh.entries())
        known.set(text, Math.ceil(place.children[index].getBoundingClientRect().height));
      place.replaceChildren();
    }
    return notes.map(({ text }) => (known.get(text) ?? 0) + AROUND);
  }
  return [heightsOf, () => known.clear()] as const;
}
