import type {
  CaptionCue,
  ClipId,
  ClipPlace,
  ExportMode,
  ExportTarget,
  EarlierDetails,
  Exported,
  ItemId,
  Playable,
  VersionId,
} from "../desktop/bindings";
import type { RecognitionSource } from "./captions/source";
import type { ChatSource } from "./chat/source";
import type { OnlineSource } from "./online/source";
import type { Clock, SetlistSource } from "./setlists/source";

/** What a screenshot shows: the item at a time on its clock, or a version that plays alone. */
interface Moment {
  item: ItemId;
  version: VersionId | null;
  /** In the version's own seconds when it plays alone. */
  seconds: number;
}

export interface PlayerSource {
  playable(item: ItemId): Promise<Playable>;
  /** Where the webview reads a saved version's file. */
  mediaUrl(item: ItemId, version: VersionId): string;
  chat: ChatSource;
  setlists: SetlistSource;
  /** The original captions on `clock`, or of the version `alone` in its own seconds. */
  captions(item: ItemId, clock: Clock, alone: VersionId | null): Promise<CaptionCue[]>;
  recognition: RecognitionSource;
  /** The names of the other channels of a collaboration, as its saved `info.json` lists them. */
  collaborators(item: ItemId): Promise<string[]>;
  /** What the item was called and described as before, newest first. */
  earlierDetails(item: ItemId): Promise<EarlierDetails[]>;
  /** Opens the item's representative version in the default player. */
  open(item: ItemId): Promise<void>;
  /** Opens a web address in the browser. */
  openLink(url: string): Promise<void>;
  /** Keeps where playback of the item is, in its clock. */
  savePosition(item: ItemId, seconds: number): Promise<void>;
  /** The factor that turns a loud version down. Measured on the first ask, which takes a while. */
  gain(item: ItemId, version: VersionId): Promise<number | null>;
  /** Saves a PNG to the person's pictures. Resolves whether `내 기록` now links it to `moment`. */
  saveScreenshot(moment: Moment, png: Blob): Promise<boolean>;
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
