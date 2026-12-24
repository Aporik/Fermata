import { fold } from "../../organize/fold";

/** As many words of a query as search uses. */
const MOST_WORDS = 8;

/** A half-open range of UTF-16 code units in the original text. */
export interface Range {
  start: number;
  end: number;
}

/** The first distinct words of a query, folded as search folds them. */
export function queryWords(query: string) {
  const words = query.split(/\s+/).map(fold).filter(Boolean);
  return [...new Set(words)].slice(0, MOST_WORDS);
}

const graphemes = new Intl.Segmenter("ja", { granularity: "grapheme" });

/**
 * Where each word appears in `text`, merged and in order, or `undefined` when a word is missing.
 * Each character folds on its own, so a match maps back to the characters it came from.
 */
export function matches(text: string, words: string[]): Range[] | undefined {
  if (words.length === 0) return undefined;
  return ranges(text, words, true);
}

/** Where any of the words appear in `text`, merged and in order. */
export function marks(text: string, words: string[]): Range[] {
  return ranges(text, words, false) ?? [];
}

/** `text` holds every word, folded as search folds them. */
export function holdsAll(text: string, words: string[]): boolean {
  const folded = fold(text);
  return words.length > 0 && words.every((word) => folded.includes(word));
}

/** Folded text by row. An edit or a reread makes new row objects, so an entry never goes stale. */
const foldedRows = new WeakMap<{ readonly text: string }, string>();

/** The row's text holds every word, as `matches` finds them. A row folds only the first time. */
export function rowHolds(row: { readonly text: string }, words: string[]): boolean {
  let folded = foldedRows.get(row);
  if (folded === undefined) {
    folded = foldCharacters(row.text).folded;
    foldedRows.set(row, folded);
  }
  return words.length > 0 && words.every((word) => folded.includes(word));
}

/**
 * Text of only these characters folds in one call: each is a grapheme of its own, folds to one code
 * unit and never combines with a neighbour. They are printable ASCII and its full-width forms,
 * common Japanese punctuation, kana, unified ideographs and Hangul syllables.
 */
const ONE_TO_ONE =
  /^[\u0020-\u007E\u3000-\u3002\u300C\u300D\u3041-\u3096\u30A1-\u30FC\u4E00-\u9FFF\uAC00-\uD7A3\uFF01-\uFF5E]*$/;

/** `text` folded by character. `sources` holds where each folded unit came from, unless in place. */
function foldCharacters(text: string): { folded: string; sources?: Range[] } {
  if (ONE_TO_ONE.test(text)) return { folded: fold(text) };
  let folded = "";
  const sources: Range[] = [];
  for (const { segment, index } of graphemes.segment(text)) {
    const part = fold(segment);
    folded += part;
    const source = { start: index, end: index + segment.length };
    for (let unit = 0; unit < part.length; unit += 1) sources.push(source);
  }
  return { folded, sources };
}

function ranges(text: string, words: string[], every: boolean): Range[] | undefined {
  const { folded, sources } = foldCharacters(text);
  const found: Range[] = [];
  for (const word of words) {
    let from = folded.indexOf(word);
    if (from < 0 && every) return undefined;
    while (from >= 0) {
      const last = from + word.length - 1;
      found.push(
        sources
          ? { start: sources[from]?.start ?? 0, end: sources[last]?.end ?? text.length }
          : { start: from, end: last + 1 },
      );
      from = folded.indexOf(word, from + 1);
    }
  }
  found.sort((a, b) => a.start - b.start);
  const merged: Range[] = [];
  for (const range of found) {
    const last = merged.at(-1);
    if (last && range.start <= last.end) last.end = Math.max(last.end, range.end);
    else merged.push({ ...range });
  }
  return merged;
}

/** `text` cut into plain and marked parts. */
export function parts(text: string, ranges: Range[]) {
  const found: { text: string; marked: boolean }[] = [];
  let from = 0;
  for (const range of ranges) {
    if (range.start > from) found.push({ text: text.slice(from, range.start), marked: false });
    found.push({ text: text.slice(range.start, range.end), marked: true });
    from = range.end;
  }
  if (from < text.length) found.push({ text: text.slice(from), marked: false });
  return found;
}
