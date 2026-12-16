import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";

/** The yt-dlp that saves run, and its updates. */
export interface YtDlpSource {
  status(): Promise<YtDlpStatus>;
  /** Checks for a newer release and installs it. Resolves when the check ends. */
  check(): Promise<YtDlpStatus>;
  setChannel(channel: YtDlpChannel): Promise<YtDlpStatus>;
  rollBack(): Promise<YtDlpStatus>;
  /** Opens the release page of the downloaded yt-dlp, with its source and notices. */
  openRelease(): Promise<void>;
  subscribe(listener: (status: YtDlpStatus) => void): Promise<void>;
}
