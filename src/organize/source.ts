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
  /** Puts a tag on the item or takes it off, a built-in one by its key. */
  setTag(item: ItemId, tag: string, on: boolean): Promise<UserWorkDto>;
  /** Adds a clip, or renames or moves the one with the same ID. */
  saveClip(item: ItemId, clip: ClipInput): Promise<UserWorkDto>;
  deleteClip(item: ItemId, clip: ClipId): Promise<UserWorkDto>;
  /** The items that the person hid. */
  hidden(): Promise<ItemId[]>;
  /** Takes the items out of lists, or back with `hidden` false. Their files stay. */
  hide(items: ItemId[], hidden: boolean): Promise<void>;
  /** Screenshots taken with this install, and every item's clips and notes. */
  records(): Promise<RecordsDto>;
  /** The PNG of a screenshot. */
  screenshotUrl(id: string): string;
  /** Every tag of the person's own on an item, once each. */
  tags(): Promise<string[]>;
  /** In the order asked. An item the Archive no longer holds is left out. */
  items(ids: ItemId[]): Promise<LibraryItem[]>;
  collections(): Promise<CollectionDto[]>;
  createCollection(name: string, items: ItemId[]): Promise<CollectionDto>;
  updateCollection(collection: CollectionDto): Promise<CollectionDto>;
  deleteCollection(id: CollectionId): Promise<void>;
}
