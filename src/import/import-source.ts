import type {
  EntryId,
  EntryStatus,
  Found,
  ImportLibrary,
  ImportPlan,
  Target,
} from "../desktop/bindings";

/** What the import screen asks of the desktop app, or of a preview fixture. */
export interface ImportSource {
  library(): Promise<ImportLibrary>;
  /** Files, or one folder. Empty when the person closes the dialog. */
  pick(folder: boolean): Promise<string[]>;
  /** Reports each entry and orphan on `onFound` as it is found, then resolves to the plan. */
  plan(paths: string[], onFound: (found: Found) => void): Promise<ImportPlan>;
  setExcluded(plan: ImportPlan, ids: EntryId[], excluded: boolean): Promise<ImportPlan>;
  move(plan: ImportPlan, ids: EntryId[], target: Target): Promise<ImportPlan>;
  /** Resolves to the batch number. Every state of every entry reaches `onStatus`. */
  start(plan: ImportPlan, onStatus: (status: EntryStatus) => void): Promise<number>;
  /** Cancels one entry, or the whole batch when `entry` is `null`. */
  cancel(batch: number, entry: EntryId | null): Promise<void>;
  open(item: string): Promise<void>;
}
