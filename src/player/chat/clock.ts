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

/**
 * Seconds into a version whose time falls as `map` at `ms` on the broadcast clock, or `Infinity`
 * where the clock stops counting, 24 days into a broadcast.
 */
export function secondsAt(map: readonly ClockSpan[], ms: number): number {
  if (ms >= MOST_MS) return Infinity;
  let index = 0;
  for (const [at, span] of map.entries()) if (span.broadcast <= ms) index = at;
  const span = map[index];
  if (!span) return Math.max(ms / 1000, 0);
  // Where the version skips part of the broadcast, the next span starts first.
  const end = map[index + 1]?.at ?? Infinity;
  return Math.min(span.at + Math.max(ms - span.broadcast, 0), end) / 1000;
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
