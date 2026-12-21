import type { ArchiveIntent, ArchiveStatus, Connection } from "../desktop/bindings";

/** What the first run asks of the desktop app, or of a preview fixture. */
export interface ArchiveSource {
  status(): Promise<ArchiveStatus>;
  /** `null` when the person closes the dialog. */
  pick(): Promise<string | null>;
  /** Tries the chosen Archive again. */
  reopen(): Promise<ArchiveStatus>;
  /** A refusal resolves to a closed status with `refused`. */
  choose(folder: string, intent: ArchiveIntent): Promise<ArchiveStatus>;
  /** Whether the open Archive's folder was reachable when the app last looked, and if not, why. */
  connection(): Promise<Connection>;
  /** Opens the Archive at `folder` in place of the disconnected one. The app restarts. */
  relocate(folder: string): Promise<void>;
  /** Deletes the named leftovers in `staging/` and resolves to the status after. */
  clear(names: string[]): Promise<ArchiveStatus>;
}
