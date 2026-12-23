import { createEffect, createMemo, createSignal } from "solid-js";
import type { ItemId, VersionId } from "../desktop/bindings";
import type { PlayerSource } from "./source";

/** A saved file that plays. */
interface Saved {
  item: ItemId;
  version: VersionId;
}

/**
 * How loud to play what `saved` names, as its version was measured. It plays as it is until then,
 * and another version of the same item keeps the last level meanwhile.
 */
export function createGain(source: () => PlayerSource, saved: () => Saved | undefined) {
  const [gain, setGain] = createSignal(1);
  const playing = createMemo(saved, {
    equals: (a, b) => a?.item === b?.item && a?.version === b?.version,
  });
  createEffect(
    () => ({ source: source(), saved: playing() }),
    ({ source, saved }, previous) => {
      if (!saved || saved.item !== previous?.saved?.item) setGain(1);
      if (!saved) return;
      let current = true;
      void source
        .gain(saved.item, saved.version)
        .catch(() => null)
        .then((found) => {
          if (current) setGain(found ?? 1);
        });
      return () => {
        current = false;
      };
    },
  );
  return gain;
}
