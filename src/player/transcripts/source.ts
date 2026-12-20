import type {
  ItemId,
  TranscriptEdit,
  TranscriptOption,
  TranscriptRow,
  TranscriptView,
} from "../../desktop/bindings";
import type { Clock } from "../setlists/source";

export type View = TranscriptView;
export type Row = TranscriptRow;
export type Edit = TranscriptEdit;
export type Option = TranscriptOption;

/** The message an edit fails with when the transcript changed since the view it was made on. */
export const CHANGED = "changed";

export interface TranscriptSource {
  /** `shown` names a source to show in place of the person's choice, without saving it. */
  view(item: ItemId, clock: Clock, shown: string | null): Promise<View>;
  /** Applies an edit made on `revision`, and returns the transcript as saved, showing `shown`. */
  edit(
    item: ItemId,
    revision: number,
    edit: Edit,
    clock: Clock,
    shown: string | null,
  ): Promise<View>;
}
