import type { Account } from "../account/account";
import type { DownloadsSource } from "../downloads/source";
import type { Models, SpeechModels } from "./models";
import type { Problem } from "./problems";
import type { SystemSource } from "./source";
import type { Trash } from "./trash";
import type { YtDlp } from "./yt-dlp";

/** What the app knows and does for Settings, whether or not it is open. */
export interface SettingsApp {
  problems: Problem[];
  account: Account;
  ytDlp: YtDlp;
  downloads: DownloadsSource;
  /** An import runs or waits for a decision. */
  importing: boolean;
  onImport: () => void;
  system: SystemSource;
}

/** What the categories show, with what is read only while Settings is open. */
export interface SettingsState extends SettingsApp {
  models: Models;
  speech: SpeechModels;
  trash: Trash;
}
