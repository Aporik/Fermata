import type {
  ClipId,
  ClipPlace,
  ExportMode,
  ExportTarget,
  Exported,
  ItemId,
  Playable,
  SummaryView,
  VersionId,
} from "../desktop/bindings";
import type { ChatSource } from "./chat/source";
import type { OnlineSource } from "./online/source";
import type { SetlistSource } from "./setlists/source";
import type { TranscriptSource } from "./transcripts/source";

export interface PlayerSource {
  playable(item: ItemId): Promise<Playable>;
  /** Where the webview reads a saved version's file. */
  mediaUrl(item: ItemId, version: VersionId): string;
  chat: ChatSource;
  setlists: SetlistSource;
  transcripts: TranscriptSource;
  summary(item: ItemId): Promise<SummaryView>;
  /** Opens the item's representative version in the default player. */
  open(item: ItemId): Promise<void>;
  /** Keeps where playback of the item is, in its clock. */
  savePosition(item: ItemId, seconds: number): Promise<void>;
  /** The factor that turns a loud version down. Measured on the first ask, which takes a while. */
  gain(item: ItemId, version: VersionId): Promise<number | null>;
  /** Saves a PNG of the item at `seconds`, given as base64, to the person's pictures. */
  saveScreenshot(item: ItemId, seconds: number, png: string): Promise<void>;
  /** Where a clip plays now. */
  placeClip(item: ItemId, clip: ClipId): Promise<ClipPlace>;
  /** Asks for a folder to export into, opening at `from`. `null` when the person closes it. */
  pickExportFolder(from: string | null): Promise<string | null>;
  /** Writes a clip or a song to a new file in `folder`. `onProgress` hears the share written. */
  exportClip(
    item: ItemId,
    target: ExportTarget,
    mode: ExportMode,
    folder: string,
    onProgress: (share: number) => void,
  ): Promise<Exported>;
  /** Stops the export with this ID, which then leaves no file. */
  cancelExport(id: ClipId): Promise<void>;
  online: OnlineSource;
}
