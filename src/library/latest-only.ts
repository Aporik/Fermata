/**
 * Settles a call of `ask` that fails after a newer one was made with the answer of the newer one.
 * The desktop app ends such a search instead of reading for it, so only the newest is needed.
 */
export function latestOnly<Asked, Answer>(ask: (asked: Asked) => Promise<Answer>) {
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
