import type {
  ItemId,
  Recognition,
  RecognitionEvent,
  VersionId,
  WantedRecognition,
} from "../../desktop/bindings";
import type { Clock } from "../setlists/source";

/** Captions that this PC makes from the sound of a saved item, when the person asks for them. */
export interface RecognitionSource {
  /** What is made and can be made on `clock`, or for the version `alone`. */
  read(item: ItemId, clock: Clock, alone: VersionId | null): Promise<Recognition>;
  /** Makes the item's captions whenever it is wanted. Tries again now what failed. */
  ask(item: ItemId): Promise<void>;
  /** Takes the ask back. What is made stays. */
  stop(item: ItemId): Promise<void>;
  /** Replaces what to make captions for. `null` when Watch shows none. */
  want(wanted: WantedRecognition | null): Promise<void>;
  /** Only the last subscriber hears how the work goes, beginning with how it goes now. */
  subscribe(listener: (event: RecognitionEvent) => void): Promise<void>;
}
