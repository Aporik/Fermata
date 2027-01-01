import { useContext } from "solid-js";
import type { ItemId, VersionId } from "../../desktop/bindings";
import { DownloadsSourceContext } from "../../downloads/source";
import { toastError } from "../../ui/components/error-text";
import type { Clock } from "../setlists/source";
import type { PlayerSource } from "../source";
import { TranslationContext } from "../translation/translation";
import { createPlayerCaptions } from "./player-captions";
import { createRecognition } from "./recognition";

/** The captions of what a Watch page plays, and those that this PC can make for it. */
export function createWatchCaptions(options: {
  item: () => ItemId;
  source: () => PlayerSource;
  clock: () => Clock;
  /** The version that plays alone, in its own seconds. */
  alone: () => VersionId | null;
  /** The version that represents the item. */
  version: () => VersionId | null;
}) {
  const translation = useContext(TranslationContext);
  const models = useContext(DownloadsSourceContext);
  const recognition = createRecognition({
    bar: () => ({
      item: options.item(),
      clock: options.clock(),
      alone: options.alone(),
      version: options.version(),
    }),
    source: () => options.source().recognition,
    model: () => models.speechModel(),
    on: () => translation.captionMode() !== "off",
    turnOn: () => void translation.chooseCaptions(translation.captionLanguage()),
    fail: (error) => toastError("요청을 처리하지 못했어요.", error),
  });
  const captions = createPlayerCaptions({ ...options, made: recognition.made });
  return { captions, recognition };
}
