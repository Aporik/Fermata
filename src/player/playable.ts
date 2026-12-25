import { createSignal } from "solid-js";
import type { Playable } from "../desktop/bindings";

interface Options {
  read: () => Promise<Playable>;
  /** The first read failed. */
  onUnread: () => void;
}

/** What the watch page plays, and what a later read says of the same item. */
export function createPlayable(options: Options) {
  const [playable, setPlayable] = createSignal(() =>
    options.read().catch((error: unknown) => {
      options.onUnread();
      throw error;
    }),
  );
  const [reread, setReread] = createSignal<Playable>();
  /** Counts the reads and what replaced them, so an answer that something overtook is dropped. */
  let turn = 0;
  function put(found: Playable | undefined) {
    turn += 1;
    setReread(found);
  }
  return {
    playable,
    /** The later read. What plays stays until `play` takes it. */
    reread,
    /** The item as last read, for what shows beside the player. */
    latest: () => reread() ?? playable(),
    readAgain: () => {
      const mine = ++turn;
      options.read().then(
        (found) => {
          if (mine === turn) put(found);
        },
        () => undefined,
      );
    },
    /** Takes a later read that the page made itself. */
    keep: (found: Playable) => {
      put(found);
    },
    play: (found: Playable) => {
      put(undefined);
      setPlayable(found);
    },
  };
}
