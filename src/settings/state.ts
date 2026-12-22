import type { Account } from "../account/account";
import type { DownloadsSource } from "../downloads/source";
import type { Models } from "./models";
import type { Problem } from "./problems";
import type { Trash } from "./trash";
import type { YtDlp } from "./yt-dlp";

/** What the app knows and does for Settings, whether or not it is open. */
export interface SettingsApp {
  problems: Problem[];
  account: Account;
  ytDlp: YtDlp;
  downloads: DownloadsSource;
  /** Follows the registered channels. `undefined` until it is read. */
  automation: boolean | undefined;
  onAutomation: (on: boolean) => void;
  /** An import runs or waits for a decision. */
  importing: boolean;
  onImport: () => void;
  openLogs: () => Promise<void>;
}

/** What the categories show, with what is read only while Settings is open. */
export interface SettingsState extends SettingsApp {
  summary: Models;
  translation: Models;
  trash: Trash;
}
