import type { ChatMessage, ClockSpan } from "../../desktop/bindings";

const MOST_MS = 2 ** 31 - 1;

/** Milliseconds on the broadcast clock at `seconds` into a version whose time falls as `map`. */
export function broadcastMs(map: readonly ClockSpan[], seconds: number): number {
  // The span that holds the position, or the one it follows, or before every span the first.
  let span = map[0];
  for (const next of map) {
    if (next.at > seconds * 1000) break;
    span = next;
  }
  const ms = Math.round(seconds * 1000) + (span ? span.broadcast - span.at : 0);
  return Math.min(Math.max(ms, -MOST_MS), MOST_MS);
}

/** How many of `messages`, ordered by time, fall at or before `ms`. */
export function countUntil(messages: readonly ChatMessage[], ms: number): number {
  let low = 0;
  let high = messages.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (messages[middle].at <= ms) low = middle + 1;
    else high = middle;
  }
  return low;
}
