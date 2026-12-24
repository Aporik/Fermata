/**
 * Runs one call of `ask` at a time and keeps one waiting. A newer call replaces the waiting one,
 * which then settles with the newer answer. Every running call finishes, and one with the same
 * arguments is asked again, since what it reads may have changed.
 */
export function latestOnly<Asked, Answer>(ask: (asked: Asked) => Promise<Answer>) {
  let latest: Asked;
  let running: Promise<void> | undefined;
  let waiting: Promise<Answer> | undefined;
  function start() {
    const answer = ask(latest);
    const end = () => {
      running = undefined;
    };
    running = answer.then(end, end);
    return answer;
  }
  // Async, so each caller gets its own promise. Solid tells the runs of a memo apart by them.
  return async (asked: Asked): Promise<Answer> => {
    latest = asked;
    if (!waiting) {
      if (!running) return start();
      waiting = running.then(() => {
        waiting = undefined;
        return start();
      });
    }
    return waiting;
  };
}
