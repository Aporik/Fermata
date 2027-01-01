import { createMemo, useContext } from "solid-js";
import type { ItemId, VersionId } from "../../desktop/bindings";
import type { Clock } from "../setlists/source";
import type { PlayerSource } from "../source";
import { isKorean, TranslationContext } from "../translation/translation";
import { createCaptions } from "./captions";

/** The captions of what the page plays, translated while the person's mode asks for Korean. */
export function createPlayerCaptions(options: {
  item: () => ItemId;
  source: () => PlayerSource;
  clock: () => Clock;
  /** The version that plays alone, in its own seconds. */
  alone: () => VersionId | null;
  /** Grows whenever the same media may have more of them. */
  made?: () => number;
}) {
  const translation = useContext(TranslationContext);
  const korean = createMemo(() => isKorean(translation.captionMode()));
  return createCaptions(
    () => ({
      item: options.item(),
      clock: options.clock(),
      alone: options.alone(),
      korean: korean(),
      made: options.made?.(),
    }),
    {
      captions: (item, clock, alone) => options.source().captions(item, clock, alone),
      translated: (item, clock, alone) => translation.source().captions(item, clock, alone),
      listen: (listener) => translation.listen(listener),
    },
  );
}
