import { createEffect, createSignal, untrack } from "solid-js";

/**
 * Reads again whenever `asked` changes, and drops an answer that a newer question overtook. The
 * last value stays while the next is read. `undefined` asks nothing.
 */
export function createLatest<Asked, Answer>(
  asked: () => Asked | undefined,
  read: (asked: Asked) => Promise<Answer>,
) {
  const [state, setState] = createSignal<{ value?: Answer; error?: unknown }>({});
  const [turn, setTurn] = createSignal(0);
  createEffect(
    () => ({ question: asked(), turn: turn() }),
    ({ question }) => {
      if (question === undefined) return;
      let stale = false;
      // Only the question decides when to read again.
      untrack(() => read(question)).then(
        (value) => {
          if (!stale) setState({ value });
        },
        (error: unknown) => {
          if (!stale) setState(({ value }) => ({ value, error }));
        },
      );
      return () => {
        stale = true;
      };
    },
  );
  return {
    /** `undefined` until something is read. */
    value: () => state().value,
    /** Why the last read failed. */
    error: () => state().error,
    reload: () => void setTurn((count) => count + 1),
  };
}
