import type { ArchiveIntent, ArchiveStatus } from "../desktop/bindings";

/** What the first run asks of the desktop app, or of a preview fixture. */
export interface ArchiveSource {
  status(): Promise<ArchiveStatus>;
  /** `null` when the person closes the dialog. */
  pick(): Promise<string | null>;
  /** A refusal resolves to a closed status with a `problem`. */
  choose(folder: string, intent: ArchiveIntent): Promise<ArchiveStatus>;
  /** Deletes the named leftovers in `staging/` and resolves to the status after. */
  clear(names: string[]): Promise<ArchiveStatus>;
}
