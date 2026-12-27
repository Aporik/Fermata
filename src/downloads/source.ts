import type {
  ApiCheck,
  DownloadEventDto,
  ItemId,
  ItemResults,
  LanguageModels,
  ModelPurpose,
  QualityDto,
  SingingInput,
  PromotionDto,
  SingingJobs,
  SummaryJob,
  TranscriptJob,
  VersionId,
} from "../desktop/bindings";

/** Saves YouTube items with the bundled yt-dlp. */
export interface DownloadsSource {
  /** What the item already has, so its menu says what would run again. */
  itemResults(item: ItemId): Promise<ItemResults>;
  singingInputs(item: ItemId): Promise<SingingInput[]>;
  analyzeSinging(item: ItemId, version: VersionId | null): Promise<void>;
  singingJobs(): Promise<SingingJobs>;
  cancelSinging(item: ItemId): Promise<void>;
  /** Clears the ended analyses of `items` from the jobs. Their results stay. */
  dismissSinging(items: ItemId[]): Promise<void>;
  automaticDetection(): Promise<boolean>;
  setAutomaticDetection(on: boolean): Promise<void>;
  transcribe(item: ItemId): Promise<void>;
  transcriptJobs(): Promise<TranscriptJob[]>;
  cancelTranscript(item: ItemId): Promise<void>;
  /** Clears the ended runs of `items` from the jobs. Their transcripts stay. */
  dismissTranscripts(items: ItemId[]): Promise<void>;
  automaticTranscription(): Promise<boolean>;
  setAutomaticTranscription(on: boolean): Promise<void>;
  summarize(item: ItemId, regenerate: boolean): Promise<void>;
  summaryJobs(): Promise<SummaryJob[]>;
  cancelSummary(item: ItemId): Promise<void>;
  /** Clears the ended runs of `items` from the jobs. Their summaries stay. */
  dismissSummaries(items: ItemId[]): Promise<void>;
  automaticSummary(): Promise<boolean>;
  setAutomaticSummary(on: boolean): Promise<void>;
  languageModels(purpose: ModelPurpose): Promise<LanguageModels>;
  /** Downloads the model, or tries again now. */
  downloadLanguageModel(purpose: ModelPurpose, id: string): Promise<void>;
  /** Cancels the model's download. One that has finished by then stays installed. */
  cancelLanguageModel(purpose: ModelPurpose, id: string): Promise<void>;
  /** Deletes the model's file. */
  removeLanguageModel(purpose: ModelPurpose, id: string): Promise<void>;
  /** Uses the model, which has to be installed, from now on. */
  chooseLanguageModel(purpose: ModelPurpose, id: string): Promise<void>;
  /** Uses the saved API connection from now on. */
  chooseLanguageApi(purpose: ModelPurpose): Promise<void>;
  /** Checks a connection, then saves and uses it. Without a key it uses the saved one. */
  connectLanguageApi(
    purpose: ModelPurpose,
    address: string,
    key: string | null,
    model: string,
  ): Promise<ApiCheck>;
  stopApiCheck(): Promise<void>;
  /** Deletes the saved address and key, which must not be in use. */
  forgetApi(): Promise<void>;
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
  /** The state of every promotion that has something to show. */
  promotions(): Promise<PromotionDto[]>;
  subscribePromotions(listener: (event: PromotionDto) => void): Promise<void>;
}
