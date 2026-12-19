import type {
  DownloadEventDto,
  ItemId,
  QualityDto,
  SingingInput,
  SingingJob,
  VersionId,
} from "../desktop/bindings";

/** Saves YouTube items with the bundled yt-dlp. */
export interface DownloadsSource {
  singingInputs(item: ItemId): Promise<SingingInput[]>;
  analyzeSinging(item: ItemId, version: VersionId | null): Promise<void>;
  singingJobs(): Promise<SingingJob[]>;
  cancelSinging(item: ItemId): Promise<void>;
  automaticDetection(): Promise<boolean>;
  setAutomaticDetection(on: boolean): Promise<void>;
  save(item: ItemId, quality: QualityDto): Promise<void>;
  /** Saves the full chat replay beside the item's earlier chat files. */
  saveChat(item: ItemId): Promise<void>;
  cancel(item: ItemId): Promise<void>;
  /** The last state of every running save. */
  running(): Promise<DownloadEventDto[]>;
  subscribe(listener: (event: DownloadEventDto) => void): Promise<void>;
}
