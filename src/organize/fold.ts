/** NFKC, lowercase, then katakana as hiragana, as the Archive compares tags. */
export function fold(text: string) {
  return text
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[\u30A1-\u30F6\u30FD\u30FE]/g, (kana) =>
      String.fromCharCode(kana.charCodeAt(0) - 0x60),
    );
}
