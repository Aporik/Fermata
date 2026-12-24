/**
 * Settles a call of `ask` that fails after a newer one was made with the answer of the newer one.
 * Limits no calls itself: `ask` must fail those that a newer one replaced, as the searches of the
 * desktop app do. Wrap any other `ask` in `latestOnly`.
 */
export function orNewer<Asked, Answer>(ask: (asked: Asked) => Promise<Answer>) {
  let latest: Promise<Answer> | undefined;
  return (asked: Asked): Promise<Answer> => {
    const answer: Promise<Answer> = ask(asked).catch((error: unknown) => {
      if (!latest || latest === answer) throw error;
      return latest;
    });
    latest = answer;
    return answer;
  };
}
