import type {
  ApiCheck,
  DownloadEventDto,
  ItemId,
  LanguageModels,
  QualityDto,
  SingingInput,
  PromotionJob,
  SingingJobs,
  SummaryJob,
  TranscriptJob,
  VersionId,
} from "../desktop/bindings";

/** Saves YouTube items with the bundled yt-dlp. */
export interface DownloadsSource {
  singingInputs(item: ItemId): Promise<SingingInput[]>;
  analyzeSinging(item: ItemId, version: VersionId | null): Promise<void>;
  runningPromotion(): Promise<PromotionJob | null>;
  singingJobs(): Promise<SingingJobs>;
  cancelSinging(item: ItemId): Promise<void>;
  automaticDetection(): Promise<boolean>;
  setAutomaticDetection(on: boolean): Promise<void>;
  /** Whether a run succeeded, so the menu offers `다시 생성`. */
  transcriptGenerated(item: ItemId): Promise<boolean>;
  transcribe(item: ItemId): Promise<void>;
  transcriptJobs(): Promise<TranscriptJob[]>;
  cancelTranscript(item: ItemId): Promise<void>;
  automaticTranscription(): Promise<boolean>;
  setAutomaticTranscription(on: boolean): Promise<void>;
  summarize(item: ItemId, regenerate: boolean): Promise<void>;
  summaryJobs(): Promise<SummaryJob[]>;
  cancelSummary(item: ItemId): Promise<void>;
  automaticSummary(): Promise<boolean>;
  setAutomaticSummary(on: boolean): Promise<void>;
  summaryModels(): Promise<LanguageModels>;
  /** Uses the model on this PC from now on. */
  chooseSummaryModel(id: string): Promise<void>;
  /** Uses the saved API connection from now on. */
  chooseSummaryApi(): Promise<void>;
  /** Checks a connection, then saves and uses it. Without a key it uses the saved one. */
  connectSummaryApi(address: string, key: string | null, model: string): Promise<ApiCheck>;
  stopSummaryApiCheck(): Promise<void>;
  /** Deletes the saved address and key, which must not be in use. */
  forgetSummaryApi(): Promise<void>;
  save(item: ItemId, quality: QualityDto): Promise<void>;
  /** Saves the full chat replay beside the item's earlier chat files. */
  saveChat(item: ItemId): Promise<void>;
  /** Stops the item's save and its chat replay. */
  cancel(item: ItemId): Promise<void>;
  /** Stops only the item's chat replay. */
  cancelChat(item: ItemId): Promise<void>;
  /** The last state of every running save and chat replay. */
  running(): Promise<DownloadEventDto[]>;
  subscribe(listener: (event: DownloadEventDto) => void): Promise<void>;
}
