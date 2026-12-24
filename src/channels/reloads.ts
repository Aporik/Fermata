import { onSettled } from "solid-js";
import type { ChannelId } from "../desktop/bindings";

export type Reloads = ReturnType<typeof createReloads>;

/**
 * How long reads rest after the last one ended, at least and at most. In between they rest as long
 * as it took, so a busy scan spends about half its time on them.
 */
const REST_MIN_MS = 250;
const REST_MAX_MS = 1000;

/**
 * Decides when the shown lists are read again. The first event reads at once. Events that arrive
 * during that read or the rest after it share one read, so the last state always shows.
 */
export function createReloads(options: {
  /** Starts the reads. `touches` tells whether a channel may have changed. */
  read: (touches: (id: ChannelId) => boolean) => void;
}) {
  /** The changed channels no read covers yet. `undefined` in it stands for any channel. */
  let waiting = new Set<ChannelId | undefined>();
  let running = 0;
  let startedAt = 0;
  let resting: ReturnType<typeof setTimeout> | undefined;

  function run() {
    const changed = waiting;
    waiting = new Set();
    // The reads start with the next flush, and one that shows nothing starts none.
    rest(REST_MIN_MS);
    options.read((id) => changed.has(id) || changed.has(undefined));
  }
  function rest(ms: number) {
    clearTimeout(resting);
    resting = setTimeout(() => {
      resting = undefined;
      runWaiting();
    }, ms);
  }
  function runWaiting() {
    if (waiting.size && !running && resting === undefined) run();
  }
  function settle() {
    running--;
    if (!running) rest(Math.min(Math.max(Date.now() - startedAt, REST_MIN_MS), REST_MAX_MS));
  }
  onSettled(() => () => {
    waiting.clear();
    clearTimeout(resting);
  });

  return {
    /** Reads again for an event, which can come in bursts. Without an ID, any channel changed. */
    soon(id?: ChannelId) {
      waiting.add(id);
      runWaiting();
    },
    /**
     * Reads again without a wait, as after an action by the person. A state written in the same batch
     * shows together with what the read brings.
     */
    now(id?: ChannelId) {
      waiting.add(id);
      run();
    },
    /** Counts `answer` as a read under way. Every read that `read` leads to goes through here. */
    track<T>(answer: Promise<T>): Promise<T> {
      if (!running) startedAt = Date.now();
      running++;
      answer.then(settle, settle);
      return answer;
    },
  };
}
