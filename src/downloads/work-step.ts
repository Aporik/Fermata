import type {
  ApiProblem,
  DetectionFailure,
  DownloadStatusDto,
  FailureReason,
  Published,
  QualityDto,
  RecordingStateDto,
  SingingJob,
  SummaryJob,
  TranscriptJob,
  VersionId,
} from "../desktop/bindings";
import { bytes } from "../import/format";
import type { ControlId } from "../settings/target";
import { describeDelay, describeGap, describeRecording, recordingStatus } from "../live/describe";
import type { IconName } from "../ui/components/icon";
import type { Status } from "../ui/components/status";
import { formatClock, formatWhen, formatWhole } from "../ui/format";
import { apiProblems } from "./api-problems";
import {
  blockedCause,
  causeOf,
  describe,
  describeRetry,
  parts,
  promotionLabel,
  received,
  type OpenPromotion,
} from "./describe";
import { isOver } from "./ended";
import { speakerOf, stopRecording, type SaveStates } from "./step";

/** What Fermata does for a video, in the order it does it. A status names it with `short`. */
export const kinds = {
  save: { label: "영상 저장", short: "영상", icon: "film" },
  chat: { label: "채팅 저장", short: "채팅", icon: "comment" },
  singing: { label: "노래 구간 분석", short: "노래 구간", icon: "music" },
  transcript: { label: "스크립트 생성", short: "스크립트", icon: "captions" },
  summary: { label: "요약 생성", short: "요약", icon: "fileText" },
} satisfies Record<string, { label: string; short: string; icon: IconName }>;

export type Kind = keyof typeof kinds;

/** Asks for a step again just as it was asked for. */
export type Again =
  | { kind: "save"; quality: QualityDto }
  | { kind: "chat" }
  | { kind: "singing"; version: VersionId | null }
  | { kind: "transcript" }
  | { kind: "summary"; regenerate: boolean };

interface Stop {
  /** `finish` keeps what arrived. */
  does: "cancel" | "finish";
  label: string;
  disabled: boolean;
}

interface Meter {
  /** The percentage done. `null` while the total is unknown. */
  value: number | null;
  /** How much of how much, such as `1.0 / 2.5 GB`. */
  amount?: string;
  /** What the time left goes by. Another `part` starts over. */
  pace?: { part: string; done: number; total: number };
}

/** The control in Settings that solves a problem. */
export type Fix = Extract<ControlId, "setting-sign-in" | "setting-summary-model" | "setting-tool">;

type State =
  /** Still in the queue, and goes on by itself once the person fixed it. */
  | { phase: "problem"; state: "blocked"; reason: string; fix: Fix; stop: Stop }
  | {
      phase: "problem";
      state: "failed";
      reason: string;
      /** What the tool or Windows said, to copy into a report. */
      error?: string;
      fix?: Fix;
      /** Missing where another attempt cannot help. */
      again?: Again;
    }
  | {
      phase: "running";
      state: "recording";
      started: string;
      /** How late it began. */
      delay?: string;
      /** The ranges of the broadcast that it lacks. */
      gaps: string[];
      reconnects: number;
      stop: Stop;
    }
  | { phase: "running"; state: "working"; meter: Meter; stop?: Stop }
  /** `queue` waits for its turn or its next attempt, the others for something outside Fermata. */
  | {
      phase: "waiting";
      for: "queue" | "broadcast" | "replay";
      reason?: string;
      /** What the last try failed with, to copy into a report. */
      error?: string;
      stop?: Stop;
    }
  | {
      phase: "done";
      outcome: "saved" | "cancelled" | "absent";
      /** Why there is nothing to save. */
      reason?: string;
      /** When it ended, in milliseconds. Unknown when it ended before this window followed it. */
      at?: number;
      result?: Result;
      again?: Again;
    };

/** Where a result shows. Song sections open in their own dialog. */
type Result = { href: string } | { singing: VersionId | null };

/** One kind of work on one video. */
export type WorkStep = State & {
  kind: Kind;
  status: Status;
  label: string;
  /** The heading over a closed row says as much as `label` does. */
  plain?: boolean;
};

const cancel: Stop = { does: "cancel", label: "취소", disabled: false };

/** Reasons that the same request meets again. */
const hopeless = new Set<FailureReason>([
  "unavailable",
  "notYoutube",
  "missingTool",
  "chatChanged",
]);

/** Where the settings fix a failed save. */
const fixes: Partial<Record<FailureReason, Fix>> = {
  signInRequired: "setting-sign-in",
  expired: "setting-sign-in",
  outdated: "setting-tool",
};

/** API problems that pass on their own, so nothing in the settings fixes them. */
const passing = new Set<ApiProblem>(["busy", "timeout", "server"]);

const analysisFailures: Record<DetectionFailure, string> = {
  package: "모델을 준비하지 못했어요",
  missing_media: "분석할 내용을 찾지 못했어요",
  io: "임시 폴더에 쓰지 못했어요",
  tool: "앱에 포함된 도구를 실행하지 못했어요",
  download: "오디오를 받지 못했어요",
  decode: "파일의 소리를 읽지 못했어요",
  model: "모델이 작업을 끝내지 못했어요",
  storage: "Archive에서 읽거나 쓰지 못했어요",
};

const units = [
  { name: "GB", size: 1e9, digits: 1 },
  { name: "MB", size: 1e6, digits: 0 },
  { name: "KB", size: 1e3, digits: 0 },
];

/** Such as `1.0 / 2.5 GB`, both in the unit of the total. */
function bytesOf(done: number, total: number) {
  const unit = units.find(({ size }) => total >= size) ?? { name: "B", size: 1, digits: 0 };
  const text = (size: number) => (size / unit.size).toFixed(unit.digits);
  return `${text(Math.min(done, total))} / ${text(total)} ${unit.name}`;
}

/** How far a clock has moved through `total` seconds. */
function clockMeter(part: string, done: number, total: number | null): Meter {
  if (!total) return { value: null, amount: done > 0 ? formatClock(done) : undefined };
  return {
    value: Math.min(99, Math.floor((done * 100) / total)),
    // A chat can go on after the video ends.
    amount: `${formatClock(Math.min(done, total))} / ${formatClock(total)}`,
    pace: { part, done, total },
  };
}

function transferMeter(status: DownloadStatusDto): Meter {
  if (status.state !== "downloading") return { value: null };
  const { part, size } = status;
  if (!size) return { value: null, amount: bytes(status.received) };
  return {
    value: received(status),
    amount: bytesOf(status.received, size),
    pace: { part, done: status.received, total: size },
  };
}

const queuedStep = (kind: Kind): WorkStep => ({
  kind,
  status: "queued",
  label: "대기 중",
  plain: true,
  phase: "waiting",
  for: "queue",
  stop: cancel,
});

const cancelledStep = (kind: Kind, again: Again, at?: number): WorkStep => ({
  kind,
  status: "cancelled",
  label: "취소됨",
  phase: "done",
  outcome: "cancelled",
  at,
  again,
});

const failedStep = (
  kind: Kind,
  why: { reason: string; error?: string; fix?: Fix; again?: Again },
): WorkStep => ({
  kind,
  status: "failed",
  label: kinds[kind].label + " 실패",
  phase: "problem",
  state: "failed",
  ...why,
});

/**
 * What saving the video does now: its recording, the replay after it, or a download. A broadcast
 * is `published` when it starts.
 */
export function saveStep(states: SaveStates, published: Published | null): WorkStep | undefined {
  const speaker = speakerOf(states);
  switch (speaker?.from) {
    case undefined:
      return undefined;
    case "recording":
      return recordingStep(speaker.state, published);
    case "promotion":
      return promotionStep(speaker.state);
    case "save":
      return downloadStep("save", speaker.state);
    default: {
      const _exhaustive: never = speaker;
      return _exhaustive;
    }
  }
}

/** The start still to come. A look at the stream after it means that the broadcast was moved. */
function startOf(published: Published | null, next: string | null) {
  if (published?.precision !== "exact") return undefined;
  const at = Date.parse(published.at);
  return at > Date.now() && (next === null || Date.parse(next) <= at) ? published.at : undefined;
}

function recordingStep(
  recording: RecordingStateDto,
  published: Published | null,
): WorkStep | undefined {
  const status = recordingStatus(recording);
  if (!status) return undefined;
  switch (recording.state) {
    case "waiting": {
      const start = startOf(published, recording.next);
      return {
        kind: "save",
        status,
        label: "녹화 예약됨",
        phase: "waiting",
        for: "broadcast",
        reason: start ? `${formatWhen(start)} 시작 예정` : describeRecording(recording),
        stop: { does: "cancel", ...stopRecording(recording) },
      };
    }
    case "recording":
    case "finalizing": {
      const stop: Stop = { does: "finish", ...stopRecording(recording) };
      if (recording.state === "finalizing")
        return {
          kind: "save",
          status,
          label: "녹화 정리 중",
          phase: "running",
          state: "working",
          meter: { value: null },
          stop,
        };
      return {
        kind: "save",
        status,
        label: "녹화 중",
        phase: "running",
        state: "recording",
        started: recording.started,
        delay: recording.delay === null ? undefined : describeDelay(recording.delay),
        gaps: recording.gaps.map(describeGap),
        reconnects: recording.part - 1,
        stop,
      };
    }
    case "ended":
    case "missed":
      return {
        kind: "save",
        status,
        label: recording.state === "missed" ? "녹화 못 함" : "녹화 실패",
        phase: "problem",
        state: "failed",
        reason: describeRecording(recording),
      };
    case "cancelled":
      return undefined;
    default: {
      const _exhaustive: never = recording;
      return _exhaustive;
    }
  }
}

function promotionStep(promotion: OpenPromotion): WorkStep {
  const facts = { kind: "save", label: promotionLabel(promotion) } as const;
  if (promotion.state === "waiting")
    return {
      ...facts,
      status: "queued",
      phase: "waiting",
      for: "replay",
      reason: "YouTube에 다시보기가 올라오면 저장해요",
    };
  return {
    ...facts,
    status: "downloading",
    phase: "running",
    state: "working",
    meter: promotion.state === "saving" ? transferMeter(promotion.status) : { value: null },
  };
}

/** A save or a chat replay job. */
export function downloadStep(
  kind: "save" | "chat",
  status: DownloadStatusDto,
  at?: number,
): WorkStep | undefined {
  const working = (label: string, meter: Meter, disabled = false): WorkStep => ({
    kind,
    status: "downloading",
    label,
    phase: "running",
    state: "working",
    meter,
    stop: { ...cancel, disabled },
  });
  const again = (quality: QualityDto | null): Again =>
    kind === "chat" ? { kind } : { kind, quality: quality ?? { kind: "best" } };
  switch (status.state) {
    case "queued":
      return queuedStep(kind);
    case "retrying":
      return {
        kind,
        status: "queued",
        label: describeRetry(status.at),
        phase: "waiting",
        for: "queue",
        reason: causeOf(status.reason, status.detail),
        error: status.detail,
        stop: cancel,
      };
    case "blocked":
      return {
        kind,
        ...(status.reason === "expired"
          ? { status: "signInExpired", label: "로그인 만료" }
          : { status: "signInNeeded", label: "로그인 필요" }),
        phase: "problem",
        state: "blocked",
        reason: blockedCause(status.reason),
        fix: "setting-sign-in",
        stop: cancel,
      };
    case "downloading":
      return working(`${parts[status.part]} 다운로드 중`, transferMeter(status));
    case "chat":
      return working(describe(status), clockMeter("chat", status.reached, status.length));
    case "preparing":
    case "processing":
      return working(describe(status), { value: null });
    case "publishing":
      // Publishing moves files into the Archive and cannot stop halfway.
      return working(describe(status), { value: null }, true);
    case "done":
      return {
        kind,
        status: "saved",
        label: "저장됨",
        plain: true,
        phase: "done",
        outcome: "saved",
        at,
      };
    case "cancelled":
      return cancelledStep(kind, again(status.quality), at);
    case "dropped":
      return undefined;
    case "failed":
      // A video without a chat replay lacks none.
      if (isOver(status))
        return {
          kind,
          status: "absent",
          label: "채팅 없음",
          phase: "done",
          outcome: "absent",
          reason: causeOf(status.reason),
          at,
        };
      return failedStep(kind, {
        reason: causeOf(status.reason, status.detail),
        error: status.detail,
        fix: fixes[status.reason],
        again: hopeless.has(status.reason) ? undefined : again(status.quality),
      });
    default: {
      const _exhaustive: never = status;
      return _exhaustive;
    }
  }
}

const analysing = (kind: Kind, label: string, meter: Meter = { value: null }): WorkStep => ({
  kind,
  status: "collecting",
  label,
  phase: "running",
  state: "working",
  meter,
  stop: cancel,
});

function modelStep(kind: Kind, model: { retrying: boolean; percent: number | null }): WorkStep {
  return model.retrying
    ? { ...queuedStep(kind), label: "모델 다운로드 대기", plain: false }
    : analysing(kind, "모델 다운로드 중", { value: model.percent });
}

export function singingStep({ stage, version, duration }: SingingJob): WorkStep {
  const kind = "singing";
  switch (stage.state) {
    case "queued":
      return queuedStep(kind);
    case "cancelled":
      return cancelledStep(kind, { kind, version });
    case "failed":
      return failedStep(kind, {
        reason: analysisFailures[stage.failure],
        again: { kind, version },
      });
    case "model":
      return stage.percent === null
        ? analysing(kind, "모델 준비 중")
        : modelStep(kind, { retrying: false, percent: stage.percent });
    case "preparing":
      return analysing(kind, "분석 준비 중");
    case "fetching":
      return analysing(kind, "오디오 다운로드 중", {
        value: stage.fraction === null ? null : Math.min(100, Math.round(stage.fraction * 100)),
      });
    case "running":
      return analysing(
        kind,
        "노래 구간 분석 중",
        clockMeter("running", stage.seconds ?? 0, duration),
      );
    case "done":
      return {
        kind,
        status: "saved",
        label: stage.songs ? `노래 구간 ${formatWhole(stage.songs)}개` : "노래 구간 없음",
        phase: "done",
        outcome: "saved",
        result: { singing: version },
      };
    default: {
      const _exhaustive: never = stage;
      return _exhaustive;
    }
  }
}

export function transcriptStep({ item, stage }: TranscriptJob): WorkStep {
  const kind = "transcript";
  switch (stage.state) {
    case "queued":
      return queuedStep(kind);
    case "cancelled":
      return cancelledStep(kind, { kind });
    case "failed":
      return failedStep(kind, { reason: analysisFailures[stage.failure], again: { kind } });
    case "model":
      return modelStep(kind, stage);
    case "preparing":
      return analysing(kind, "음성 인식 준비 중");
    case "running":
      return analysing(
        kind,
        "음성 인식 중",
        clockMeter("running", stage.seconds ?? 0, stage.total),
      );
    case "done":
      return {
        kind,
        status: "saved",
        label: `스크립트 ${formatWhole(stage.segments)}줄`,
        phase: "done",
        outcome: "saved",
        result: { href: `#play/${item}/transcript/generated` },
      };
    default: {
      const _exhaustive: never = stage;
      return _exhaustive;
    }
  }
}

export function summaryStep({ item, regenerate, stage }: SummaryJob): WorkStep {
  const kind = "summary";
  const again: Again = { kind, regenerate };
  switch (stage.state) {
    case "queued":
      return queuedStep(kind);
    case "cancelled":
      return cancelledStep(kind, again);
    case "failed": {
      const { failure, problem } = stage;
      return failedStep(kind, {
        reason: problem ? apiProblems[problem] : analysisFailures[failure],
        fix: problem && !passing.has(problem) ? "setting-summary-model" : undefined,
        again,
      });
    }
    case "model":
      return modelStep(kind, stage);
    case "preparing":
      return analysing(kind, "요약 준비 중");
    case "segments":
      return analysing(kind, "요약 중", {
        value: stage.total ? Math.floor((stage.done * 100) / stage.total) : null,
        amount: `${stage.done} / ${stage.total} 구간`,
        pace: { part: "segments", done: stage.done, total: stage.total },
      });
    case "overview":
      return analysing(kind, "한눈에 정리 중");
    case "done":
      return {
        kind,
        status: "saved",
        label: `요약 ${formatWhole(stage.sentences)}문장`,
        phase: "done",
        outcome: "saved",
        result: { href: `#play/${item}/overview` },
      };
    default: {
      const _exhaustive: never = stage;
      return _exhaustive;
    }
  }
}
