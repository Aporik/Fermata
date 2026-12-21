import type {
  CaptionMode,
  ChatMode,
  ItemId,
  KoreanMessage,
  TranslatedCaptions,
  TranslationEvent,
  VersionId,
  WantedCaptions,
  WantedChat,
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
  /**
   * The Korean known so far for the chat lines `from` up to but not including `to` of a saved
   * chat's `index`, or of the chat that is still recorded without one.
   */
  chat(item: ItemId, index: number | null, from: number, to: number): Promise<KoreanMessage[]>;
  /** Replaces the captions to translate. `null` when no Korean captions show. */
  wantCaptions(wanted: WantedCaptions | null): Promise<void>;
  /** Replaces the chat to translate. `null` when no Korean chat shows. */
  wantChat(wanted: WantedChat | null): Promise<void>;
}
