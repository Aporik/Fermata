/** NFKC, lowercase, then katakana as hiragana, as the Archive compares tags. */
export function fold(text: string) {
  return text
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[\u30A1-\u30F6\u30FD\u30FE]/g, (kana) =>
      String.fromCharCode(kana.charCodeAt(0) - 0x60),
    );
}

/** The words of a search, folded. */
export function wordsOf(query: string) {
  return fold(query).split(/\s+/).filter(Boolean);
}

/** Whether every one of `words` is somewhere in `texts`. */
export function matches(words: string[], ...texts: (string | null | undefined)[]) {
  const hay = fold(texts.filter(Boolean).join("\n"));
  return words.every((word) => hay.includes(word));
}
