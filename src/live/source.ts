import type {
  DeletionDto,
  ItemId,
  RecordingDto,
  TimelineDto,
  TrashDto,
  VersionId,
} from "../desktop/bindings";

/** Recordings, live items' versions on broadcast time, and the Archive's trash. */
export interface LiveSource {
  /** Every open recording and every stream a recording waits for. */
  recordings(): Promise<RecordingDto[]>;
  subscribe(listener: (event: RecordingDto) => void): Promise<void>;
  /** The bar of each live item whose versions come from more than one source. */
  timelines(): Promise<TimelineDto[]>;
  trash(): Promise<TrashDto>;
  /** Moves the items' media to the trash. One that is recorded, saved or compared stays. */
  deleteMedia(items: ItemId[]): Promise<DeletionDto>;
  /** Brings a version back, with those that one deletion took with it. */
  restore(item: ItemId, version: VersionId): Promise<void>;
  /** Deletes trash entries for good. */
  deleteTrash(paths: string[]): Promise<void>;
}
