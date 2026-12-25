import { createEffect, createMemo, createSignal, untrack } from "solid-js";

export const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/**
 * Reads again whenever `asked` changes, and drops an answer that a newer question overtook.
 * `undefined` asks nothing, and nothing shows for it. While the next answer is read, the last one
 * stays only if it was to a question `alike`, which is the same question unless told otherwise.
 */
export function createLatest<Asked, Answer>(
  asked: () => Asked | undefined,
  read: (asked: Asked) => Promise<Answer>,
  alike: (answered: Asked, asked: Asked) => boolean = same,
) {
  interface Question {
    asked: Asked;
  }
  const [state, setState] = createSignal<
    { question: Question; value?: Answer; error?: unknown } | undefined
  >(undefined);
  const [turn, setTurn] = createSignal(0);
  /** A new object each time something else is asked, so a question that comes back is new too. */
  const current = createMemo(
    (): Question | undefined => {
      const now = asked();
      return now === undefined ? undefined : { asked: now };
    },
    { equals: same },
  );
  createEffect(
    () => ({ question: current(), turn: turn() }),
    ({ question }) => {
      if (!question) return;
      let stale = false;
      // Only the question decides when to read again.
      untrack(() => read(question.asked)).then(
        (value) => {
          if (stale) return;
          // An answer that says the same leaves the page as it is.
          setState((last) => ({ question, value: same(last?.value, value) ? last?.value : value }));
        },
        (error: unknown) => {
          if (stale) return;
          setState((last) => ({
            question,
            value: last && same(last.question, question) ? last.value : undefined,
            error,
          }));
        },
      );
      return () => {
        stale = true;
      };
    },
  );
  return {
    /** `undefined` until something is read. */
    value: () => {
      const [last, question] = [state(), current()];
      return last && question && alike(last.question.asked, question.asked)
        ? last.value
        : undefined;
    },
    /** Why the last read of what is asked now failed. */
    error: () => {
      const last = state();
      return last?.question === current() ? last?.error : undefined;
    },
    /** `value` answers what is asked now, not what was asked before. */
    fresh: () => state()?.question === current(),
    reload: () => void setTurn((count) => count + 1),
  };
}
