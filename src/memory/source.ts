import type {
  ChannelId,
  ChannelMemoryOverview,
  ChannelMoment,
  EmbeddingModelState,
  ItemId,
  ItemMemoryDetail,
  MemoryContext,
  MemoryRagAnswer,
  MemorySearchResults,
  MemoryStream,
  MemoryTermAppearance,
  PeriodFilter,
  SearchFilter,
} from "../desktop/bindings";
import type { OrganizeSource } from "../organize/source";
import type { PlayerSource } from "../player/source";

/** What `기억` asks of the desktop app, or of a preview fixture. Days begin at local midnight. */
export interface MemorySource extends Pick<PlayerSource, "playable" | "mediaUrl"> {
  overview(channel: ChannelId): Promise<ChannelMemoryOverview>;
  /** Newest first. */
  streams(channel: ChannelId, period: PeriodFilter): Promise<MemoryStream[]>;
  /** `null` once the item is gone. */
  detail(item: ItemId): Promise<ItemMemoryDetail | null>;
  /** The lines and songs that reach within `reach` seconds of `center`. */
  context(item: ItemId, center: number, reach: number): Promise<MemoryContext>;
  search(channel: ChannelId, query: string, filter: SearchFilter): Promise<MemorySearchResults>;
  /**
   * Answers `query` from the best hits of the same search, where the overview has a `ragTier`.
   * Rejects once it is cancelled or another call for the channel starts.
   */
  summarizeSearch(
    channel: ChannelId,
    query: string,
    filter: SearchFilter,
  ): Promise<MemoryRagAnswer>;
  cancelRag(channel: ChannelId): Promise<void>;
  moments(channel: ChannelId, filter: SearchFilter): Promise<ChannelMoment[]>;
  /** Every line of talk with the word, oldest first. */
  termAppearances(
    channel: ChannelId,
    term: string,
    filter: SearchFilter,
  ): Promise<MemoryTermAppearance[]>;
  /** Brings the channel up to date in the background. `overview` follows it. */
  index(channel: ChannelId): Promise<void>;
  cancelIndexing(channel: ChannelId): Promise<void>;
  /**
   * Fetches captions and top comments of the broadcasts without a transcript in the background.
   * `overview` follows it.
   */
  fetchCaptions(channel: ChannelId): Promise<void>;
  /** What was fetched stays. */
  cancelCaptionFetch(channel: ChannelId): Promise<void>;
  /** Downloads the embedding model. Nothing else does. */
  prepareModel(): Promise<EmbeddingModelState>;
  retryModel(): Promise<EmbeddingModelState>;
  /** Adds a line of its own at the end of the item's notes. */
  appendNote(item: ItemId, line: string): Promise<void>;
}

/** `notes` with `line` below what they already say. */
function withLine(notes: string, line: string): string {
  return notes + (!notes || notes.endsWith("\n") ? "" : "\n") + line;
}

export async function appendNote(
  organize: Pick<OrganizeSource, "userWork" | "setNotes">,
  item: ItemId,
  line: string,
) {
  const { notes } = await organize.userWork(item);
  await organize.setNotes(item, withLine(notes, line));
}
