/** Most time over which one batch shows. YouTube serves live chat about every 10 seconds. */
const LONGEST_MS = 10_000;
/** A batch that spans more than this is a catch-up, as after an outage. */
const CATCH_UP_MS = 15_000;

/**
 * How long after a batch of live chat arrived each of its messages shows, as far apart as they
 * were sent. `sent` holds their times in the order they arrived, and `since` is how long before
 * them the last batch came, by when the next one is due. A catch-up shows at once.
 */
export function pace(sent: readonly number[], since: number): number[] {
  // Not spread into Math.min, since a catch-up can hold more than a call takes.
  const first = sent.reduce((least, at) => Math.min(least, at), Infinity);
  const span = sent.reduce((most, at) => Math.max(most, at), -Infinity) - first;
  if (span > CATCH_UP_MS) return sent.map(() => 0);
  const scale = Math.min(1, Math.min(since, LONGEST_MS) / span);
  let latest = 0;
  // An older message that arrived later never shows before the ones above it.
  return sent.map((at) => (latest = Math.max(latest, span ? (at - first) * scale : 0)));
}
