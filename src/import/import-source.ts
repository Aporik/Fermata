import type {
  ImportChannel,
  ImportLibrary,
  ImportRequest,
  ImportStatus,
} from "../desktop/bindings";

/** What the import screen asks of the desktop app, or of a preview fixture. */
export interface ImportSource {
  library(): Promise<ImportLibrary>;
  createChannel(name: string): Promise<ImportChannel>;
  /** `null` when the person closes the file dialog. */
  pickFile(): Promise<string | null>;
  /** Resolves to the job number. Every state of the job reaches `onStatus`. */
  start(request: ImportRequest, onStatus: (status: ImportStatus) => void): Promise<number>;
  cancel(job: number): Promise<void>;
  open(item: string): Promise<void>;
}
