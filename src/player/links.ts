/** A stretch of text, with where it leads when it is an address. */
export interface TextPart {
  text: string;
  url?: string;
}

// Only the ASCII an address uses, since Korean and Japanese text often goes on right after one.
const ADDRESS = /https?:\/\/[\w\-.~%[][\w\-.~:/?#[\]@!$&()*+,;=%]*/gi;
/** Punctuation at the end belongs to the sentence. */
const TRAIL = /[.,;:!?*]+$/;
const OPENERS: Record<string, string> = { ")": "(", "]": "[" };
/** Longer ones are left as text. */
const LONGEST = 2048;
/** Where YouTube cuts a long address in a post. */
const LABEL = 37;

const count = (text: string, one: string) => text.split(one).length - 1;

/** Cuts the sentence's punctuation, and closing brackets that open nothing in the address. */
function trimmed(address: string): string {
  let url = address;
  for (;;) {
    let next = url.replace(TRAIL, "");
    const last = next.at(-1) ?? "";
    const opener = OPENERS[last];
    if (opener && count(next, last) > count(next, opener)) next = next.slice(0, -1);
    if (next === url) return url;
    url = next;
  }
}

/** The address as shown. A long one ends in `...`. */
export function linkLabel(url: string): string {
  return url.length > LABEL ? `${url.slice(0, LABEL)}...` : url;
}

/** Splits text around its `http(s)://` addresses. One already cut short stays text. */
export function linkParts(text: string): TextPart[] {
  const parts: TextPart[] = [];
  let from = 0;
  for (const match of text.matchAll(ADDRESS)) {
    const url = trimmed(match[0]);
    const end = match.index + url.length;
    const cut = text.startsWith("...", end) || text.startsWith("…", end);
    if (cut || url.length > LONGEST || !URL.canParse(url)) continue;
    if (match.index > from) parts.push({ text: text.slice(from, match.index) });
    // The app opens only a lowercase scheme.
    parts.push({ text: url, url: url.replace(/^https?/i, (scheme) => scheme.toLowerCase()) });
    from = end;
  }
  if (from < text.length) parts.push({ text: text.slice(from) });
  return parts;
}
