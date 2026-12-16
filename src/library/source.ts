import type { ItemId, LibraryItem, LibraryQuery, LibraryResults } from "../desktop/bindings";

/** What the library screen asks of the desktop app, or of a preview fixture. */
export interface LibrarySource {
  search(query: LibraryQuery): Promise<LibraryResults>;
  /** Opens the representative version in the default player. */
  open(item: ItemId): Promise<void>;
  /** Opens the item folder in the file manager. */
  reveal(item: ItemId): Promise<void>;
  thumbnailUrl(item: LibraryItem): string | undefined;
}
