import type {
  ItemId,
  LibraryItem,
  LibraryPlaylist,
  LibraryQuery,
  LibraryResults,
  PlaylistDetail,
  PlaylistId,
} from "../desktop/bindings";

/** What the library and playlist screens ask of the desktop app, or of a preview fixture. */
export interface LibrarySource {
  search(query: LibraryQuery): Promise<LibraryResults>;
  playlists(): Promise<LibraryPlaylist[]>;
  playlist(id: PlaylistId): Promise<PlaylistDetail | null>;
  /** Opens the representative version in the default player. */
  open(item: ItemId): Promise<void>;
  /** Opens the item folder in the file manager. */
  reveal(item: ItemId): Promise<void>;
  thumbnailUrl(item: LibraryItem): string | undefined;
}
