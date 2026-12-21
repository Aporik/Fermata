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

/**
 * One save can go through a recording, the promotion after it and a download of its own, and two
 * of their states can overlap. An open recording comes first, and a promotion that only waits
 * gives way to a save that runs.
 */
export function stepOf(states: {
  recording?: RecordingStateDto;
  promotion?: OpenPromotion;
  save?: DownloadStatusDto;
}): Step | undefined {
  const { recording, promotion, save } = states;
  if (recording && isOpen(recording)) return recordingStep(recording);
  if (promotion && !(promotion.state === "waiting" && save && isWorking(save)))
    return {
      from: "promotion",
      status: promotion.state === "waiting" ? "queued" : "downloading",
      ...describePromotion(promotion),
    };
  if (save) return saveStep(save);
  return recording && recordingStep(recording);
}

export function itemStep(downloads: Downloads, live: Live, item: ItemId) {
  return stepOf({
    recording: live.recording(item),
    promotion: downloads.promotion(item),
    save: downloads.status(item),
  });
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
