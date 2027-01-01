import { createContext } from "solid-js";
import type {
  ApiCheck,
  DownloadEventDto,
  ItemId,
  ItemResults,
  LanguageModels,
  QualityDto,
  SingingInput,
  PromotionDto,
  SingingJobs,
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
  /** The models that can translate. */
  languageModels(): Promise<LanguageModels>;
  /** Downloads the model, or tries again now. */
  downloadLanguageModel(id: string): Promise<void>;
  /** Cancels the model's download. One that has finished by then stays installed. */
  cancelLanguageModel(id: string): Promise<void>;
  /** Deletes the model's file. */
  removeLanguageModel(id: string): Promise<void>;
  /** Uses the model, which has to be installed, from now on. */
  chooseLanguageModel(id: string): Promise<void>;
  /** Uses the saved API connection from now on. */
  chooseLanguageApi(): Promise<void>;
  /** Checks a connection, then saves and uses it. Without a key it uses the saved one. */
  connectLanguageApi(address: string, key: string | null, model: string): Promise<ApiCheck>;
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

/** What the menus of videos and the singing dialog read and start analyses with. */
export const DownloadsSourceContext = createContext<DownloadsSource>();
