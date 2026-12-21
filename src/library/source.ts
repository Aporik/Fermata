import type {
  ChannelId,
  ChannelStats,
  Insights,
  ItemId,
  LibraryItem,
  LibraryPlaylist,
  LibraryQuery,
  LibraryResults,
  PlaylistDetail,
  PlaylistId,
  SearchScope,
  SongPage,
  SongResults,
  SourceId,
  TranscriptResults,
} from "../desktop/bindings";

/** What the library and playlist screens ask of the desktop app, or of a preview fixture. */
export interface LibrarySource {
  search(query: LibraryQuery): Promise<LibraryResults>;
  /** The broadcasts of registered channels that a Live tab last listed as live. */
  onAir(): Promise<LibraryItem[]>;
  /** The item of a YouTube video, or `null` when no channel holds it. */
  byVideo(video: string): Promise<LibraryItem | null>;
  /** Every tag of the person's own on an item, once each. */
  tags(): Promise<string[]>;
  /** Song lines of shown setlists that hold every word of the text. */
  songs(scope: SearchScope): Promise<SongResults>;
  /** Segments of shown transcripts that hold every word of the text. */
  transcripts(scope: SearchScope): Promise<TranscriptResults>;
  /** Every performance of the song `key`, or `null` when none is left. */
  song(key: string): Promise<SongPage | null>;
  /** Songs, artists and singing across the Archive. */
  insights(): Promise<Insights>;
  /** One channel's repertoire, artists and singing. */
  channelSongs(channel: ChannelId): Promise<ChannelStats | null>;
  playlists(): Promise<LibraryPlaylist[]>;
  playlist(id: PlaylistId): Promise<PlaylistDetail | null>;
  /** Opens the representative version in the default player. */
  open(item: ItemId): Promise<void>;
  /** Opens a playlist on YouTube in the browser. */
  browsePlaylist(playlist: SourceId): Promise<void>;
  /** Opens the item folder in the file manager. */
  reveal(item: ItemId): Promise<void>;
  thumbnailUrl(item: LibraryItem): string | undefined;
}
