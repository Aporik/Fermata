/**
 * Reads and edits of one part of the Archive that a screen shows, one at a time and in the order
 * the person made them, so a read never returns what a queued edit replaces, and a later edit
 * always lands last.
 */
export function createEdits<T>(options: {
  read: () => Promise<T>;
  show: (answer: T) => void;
  /** A read that nothing waited for failed. */
  onError: (error: unknown) => void;
}) {
  let queue: Promise<unknown> = Promise.resolve();
  let pending = 0;
  /** The screen may show what the Archive does not hold. */
  let stale = false;

  function refresh() {
    if (pending === 0 && stale) void reload().catch(options.onError);
  }

  function enqueue<R>(task: () => Promise<R>) {
    pending += 1;
    const run = queue.then(task).finally(() => {
      pending -= 1;
      refresh();
    });
    queue = run.catch(() => undefined);
    return run;
  }

  /**
   * Reads again. An answer is kept only when no edit was queued behind it, since the screen
   * already shows such an edit and the answer does not. A dropped answer is read again once those
   * edits land.
   */
  function reload() {
    stale = false;
    return enqueue(async () => {
      const answer = await options.read();
      if (pending > 1) stale = true;
      else options.show(answer);
    });
  }

  return {
    enqueue,
    reload,
    /** Reads again once the queue is empty, as after an edit failed. */
    spoil: () => {
      stale = true;
      refresh();
    },
  };
}
