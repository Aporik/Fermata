import type {
  ClipId,
  ClipInput,
  CollectionDto,
  CollectionId,
  ItemId,
  LibraryItem,
  RecordsDto,
  UserWorkDto,
} from "../desktop/bindings";

/** What the organizing screens ask of the desktop app, or of a preview fixture. */
export interface OrganizeSource {
  userWork(item: ItemId): Promise<UserWorkDto>;
  setNotes(item: ItemId, notes: string): Promise<UserWorkDto>;
  setTags(item: ItemId, tags: string[]): Promise<UserWorkDto>;
  setFavorite(item: ItemId, favorite: boolean): Promise<UserWorkDto>;
  /** Adds a clip, or renames or moves the one with the same ID. */
  saveClip(item: ItemId, clip: ClipInput): Promise<UserWorkDto>;
  deleteClip(item: ItemId, clip: ClipId): Promise<UserWorkDto>;
  /** Screenshots taken with this install, and every item's clips and notes. */
  records(): Promise<RecordsDto>;
  /** The PNG of a screenshot. */
  screenshotUrl(id: string): string;
  /** Every tag on an item, once each. */
  tags(): Promise<string[]>;
  favorites(): Promise<LibraryItem[]>;
  /** In the order asked. An item the Archive no longer holds is left out. */
  items(ids: ItemId[]): Promise<LibraryItem[]>;
  collections(): Promise<CollectionDto[]>;
  createCollection(name: string, items: ItemId[]): Promise<CollectionDto>;
  updateCollection(id: CollectionId, name: string, items: ItemId[]): Promise<CollectionDto>;
  deleteCollection(id: CollectionId): Promise<void>;
}
