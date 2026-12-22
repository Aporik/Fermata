import type { DownloadStatusDto, ItemId, RecordingStateDto } from "../desktop/bindings";
import { describeRecording, isOpen, recordingDetail, recordingStatus } from "../live/describe";
import type { Live } from "../live/live";
import type { Status } from "../ui/components/status";
import { describe, describePromotion, received, type OpenPromotion } from "./describe";
import type { Downloads } from "./downloads";

/** What saving an item does now, as its card, Watch and Downloads all show it. */
export type Step = {
  from: "recording" | "promotion" | "save";
  status: Status;
  label: string;
  /** The percentage received. `null` while the total is unknown. */
  value: number | null;
  /** More about the state, for a tooltip. */
  detail?: string;
  /** What stopping it is called. A promotion and a failed save offer none. */
  cancel?: { label: string; disabled: boolean };
};

/** What each part of saving an item says about it. */
export interface SaveStates {
  recording?: RecordingStateDto;
  promotion?: OpenPromotion;
  save?: DownloadStatusDto;
}

/** The part that speaks for the item. */
export type Speaker =
  | { from: "recording"; state: RecordingStateDto }
  | { from: "promotion"; state: OpenPromotion }
  | { from: "save"; state: DownloadStatusDto };

/**
 * One save can go through a recording, the promotion after it and a download of its own, and two
 * of their states can overlap. An open recording comes first, and a promotion that only waits
 * gives way to a save that runs.
 */
export function speakerOf({ recording, promotion, save }: SaveStates): Speaker | undefined {
  if (recording && isOpen(recording)) return { from: "recording", state: recording };
  if (promotion && !(promotion.state === "waiting" && save && isWorking(save)))
    return { from: "promotion", state: promotion };
  if (save) return { from: "save", state: save };
  return recording && { from: "recording", state: recording };
}

export function stepOf(states: SaveStates): Step | undefined {
  const speaker = speakerOf(states);
  switch (speaker?.from) {
    case undefined:
      return undefined;
    case "recording":
      return recordingStep(speaker.state);
    case "promotion":
      return {
        from: "promotion",
        status: speaker.state.state === "waiting" ? "queued" : "downloading",
        ...describePromotion(speaker.state),
      };
    case "save":
      return saveStep(speaker.state);
    default: {
      const _exhaustive: never = speaker;
      return _exhaustive;
    }
  }
}

/** What each part of saving `item` says now. */
export function saveStates(downloads: Downloads, live: Live, item: ItemId): SaveStates {
  return {
    recording: live.recording(item),
    promotion: downloads.promotion(item),
    save: downloads.status(item),
  };
}

export function itemStep(downloads: Downloads, live: Live, item: ItemId) {
  return stepOf(saveStates(downloads, live, item));
}

function isWorking({ state }: DownloadStatusDto) {
  return state !== "queued" && state !== "retrying" && state !== "blocked" && state !== "failed";
}

function recordingStep(recording: RecordingStateDto): Step | undefined {
  const status = recordingStatus(recording);
  if (!status) return undefined;
  return {
    from: "recording",
    status,
    label: describeRecording(recording),
    value: null,
    detail: recordingDetail(recording),
    // Ending a recording keeps what it received. One that received nothing is cancelled.
    cancel: isOpen(recording)
      ? {
          label: recording.state === "waiting" ? "녹화 취소" : "녹화 끝내기",
          disabled: recording.state === "finalizing",
        }
      : undefined,
  };
}

function saveStep(save: DownloadStatusDto): Step {
  const label = describe(save);
  if (save.state === "failed")
    return { from: "save", status: "failed", label, value: null, detail: save.detail };
  return {
    from: "save",
    status: isWorking(save) ? "downloading" : "queued",
    label,
    value: received(save),
    // Publishing moves files into the Archive and cannot stop halfway.
    cancel: { label: "취소", disabled: save.state === "publishing" },
  };
}
