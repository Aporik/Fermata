import type {
  CaptionMode,
  ChatMode,
  ItemId,
  TranslatedCaptions,
  TranslationEvent,
  VersionId,
  WantedCaptions,
  WatchModes,
} from "../../desktop/bindings";
import type { Clock } from "../setlists/source";

/** Korean for the captions and the chat of Watch, from a model on this PC or behind an API. */
export interface TranslationSource {
  /** What the person last chose, for every video. */
  modes(): Promise<WatchModes>;
  setCaptionMode(mode: CaptionMode): Promise<void>;
  setChatMode(mode: ChatMode): Promise<void>;
  /** Only the last subscriber hears of the state and of Korean as it arrives. */
  subscribe(listener: (event: TranslationEvent) => void): Promise<void>;
  /** Downloads the chosen model if it is missing. Resolves whether something can answer now. */
  prepare(): Promise<boolean>;
  /** Tries again now after a stop. */
  retry(): Promise<void>;
  /** The original captions with the Korean known so far. */
  captions(item: ItemId, clock: Clock, alone: VersionId | null): Promise<TranslatedCaptions>;
  /** Replaces the captions to translate. `null` when no Korean captions show. */
  wantCaptions(wanted: WantedCaptions | null): Promise<void>;
}
