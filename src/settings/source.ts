import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";

/** What Fermata does with the PC it runs on. */
export interface SystemSource {
  /** Whether Fermata starts in the tray when the person signs in to Windows. */
  autostart(): Promise<boolean>;
  setAutostart(on: boolean): Promise<void>;
  /** Opens the folder of the diagnostic log. */
  openLogs(): Promise<void>;
}

/** The yt-dlp that saves run, and its updates. */
export interface YtDlpSource {
  status(): Promise<YtDlpStatus>;
  /** Checks for a newer release and installs it. Resolves when the check ends. */
  check(): Promise<YtDlpStatus>;
  setChannel(channel: YtDlpChannel): Promise<YtDlpStatus>;
  /** Opens the release page of the downloaded yt-dlp, with its source and notices. */
  openRelease(): Promise<void>;
  subscribe(listener: (status: YtDlpStatus) => void): Promise<void>;
}
