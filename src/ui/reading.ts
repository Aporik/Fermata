import { createSignal, onSettled, untrack } from "solid-js";

export type Reading<T> = ReturnType<typeof createReading<T & object>>;

/** The last value a source told, which stays while a newer one is read. */
export function createReading<T extends object>(options: {
  read: () => Promise<T>;
  /** Tells every later change. May resolve to what ends it. */
  subscribe?: (listener: (value: T) => void) => Promise<(() => void) | void>;
}) {
  const [value, setValue] = createSignal<T>();
  const [unread, setUnread] = createSignal<string>();
  let disposed = false;
  let subscribed = !options.subscribe;
  let stop: (() => void) | void;
  /** Counts what may change the value, so an answer that something newer overtook is dropped. */
  let turn = 0;
  let pending = 0;
  function set(next: T) {
    turn++;
    setValue(() => next);
    setUnread(undefined);
  }
  async function reload() {
    const mine = ++turn;
    pending++;
    // Beside a value, a failure stays until the next answer.
    if (!untrack(value)) setUnread(undefined);
    try {
      if (!subscribed) {
        stop = await options.subscribe?.((next) => !disposed && set(next));
        subscribed = true;
        if (disposed) return stop?.();
      }
      const next = await options.read();
      if (!disposed && turn === mine) set(next);
    } catch (error) {
      if (!disposed && turn === mine) setUnread(String(error));
    } finally {
      pending--;
    }
  }
  onSettled(() => {
    void reload();
    return () => {
      disposed = true;
      stop?.();
    };
  });
  return {
    /** `undefined` until it is read. */
    value,
    set,
    /** Why the last read failed. */
    unread,
    reload,
    pending: () => pending > 0,
  };
}
