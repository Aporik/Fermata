import type { ItemId, PromotionDto, RecordingDto, TrashDto, VersionId } from "../desktop/bindings";

/** Recordings, live items' versions and their promotion, and the Archive's trash. */
export interface LiveSource {
  /** Every open recording and every stream a recording waits for. */
  recordings(): Promise<RecordingDto[]>;
  subscribe(listener: (event: RecordingDto) => void): Promise<void>;
  /** Every live item's promotion, without reading its files. */
  promotions(): Promise<PromotionDto[]>;
  /** One item's promotion, with what each version's file holds. */
  promotion(item: ItemId): Promise<PromotionDto | null>;
  settle(item: ItemId): Promise<void>;
  openVersion(item: ItemId, version: VersionId): Promise<void>;
  trash(): Promise<TrashDto>;
  restore(item: ItemId, version: VersionId): Promise<void>;
  /** Deletes trash entries for good. */
  deleteTrash(paths: string[]): Promise<void>;
}
