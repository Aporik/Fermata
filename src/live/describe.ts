import type {
  GapDto,
  Miss,
  OriginDto,
  RecordingStateDto,
  TrashReasonDto,
} from "../desktop/bindings";
import type { Status } from "../ui/components/status";
import { formatClock } from "../ui/format";

export const origins: Record<OriginDto, string> = {
  recording: "실시간 녹화",
  postLive: "방송 직후 다시보기",
  vod: "VOD",
  excerpt: "발췌",
  download: "다운로드",
  import: "가져온 파일",
};

export const trashReasons: Record<TrashReasonDto, string> = {
  covered: "새 버전에 내용이 모두 있어요",
  excerpted: "다른 버전에 없던 구간은 발췌로 남겼어요",
  requested: "직접 삭제했어요",
};

const misses: Record<Miss, string> = {
  never_aired: "방송이 시작되지 않았어요",
  ended: "녹화를 시작하기 전에 방송이 끝났어요",
  post_live: "녹화를 시작하기 전에 방송이 끝났어요",
  private: "방송이 비공개로 바뀌었어요",
  deleted: "방송이 삭제됐어요",
};

/** `12초`, `3분 5초`, or `1시간 2분`. */
function span(seconds: number) {
  const whole = Math.max(0, Math.round(seconds));
  if (whole < 60) return `${whole}초`;
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  if (hours) return minutes ? `${hours}시간 ${minutes}분` : `${hours}시간`;
  return whole % 60 ? `${minutes}분 ${whole % 60}초` : `${minutes}분`;
}

function point(seconds: number | null) {
  return seconds === null ? "?" : formatClock(seconds);
}

/** A broadcast range such as `0:12–1:02:33`. */
export function describeGap(gap: GapDto) {
  return `${point(gap.from)}–${point(gap.to)}`;
}

/** Days until `expires`, counting a started day as whole. */
export function daysLeft(expires: string, now = Date.now()) {
  return Math.max(0, Math.ceil((new Date(expires).getTime() - now) / 86_400_000));
}

/** The stream is being recorded or waits to be. */
export function isOpen(recording: RecordingStateDto | undefined) {
  const state = recording?.state;
  return state === "waiting" || state === "recording" || state === "finalizing";
}

export function recordingStatus(state: RecordingStateDto): Status | undefined {
  switch (state.state) {
    case "waiting":
      return "recordWaiting";
    case "recording":
      return "recording";
    case "finalizing":
      return "finalizing";
    case "ended":
      return state.ended === "failed" || state.unfinalized ? "failed" : undefined;
    case "missed":
      return "missed";
    case "cancelled":
      return undefined;
    default: {
      const _exhaustive: never = state;
      return _exhaustive;
    }
  }
}

/** Joins facts so that a line breaks between two of them, never inside one. */
export const joinFacts = (facts: readonly string[]) =>
  facts.map((fact) => fact.replaceAll(" ", "\u00a0")).join("\u00a0· ");

/** How much of the start of a broadcast its recording lacks, if any. A slow clock gives a negative delay. */
export const describeDelay = (delay: number | null) =>
  delay !== null && delay > 0 ? `방송 시작 ${span(delay)} 뒤 녹화 시작` : undefined;

/** One short line about a recording. */
export function describeRecording(state: RecordingStateDto): string {
  switch (state.state) {
    case "waiting":
      return "라이브 시작을 기다려요";
    case "recording":
      return "녹화 중";
    case "finalizing":
      return "녹화 정리 중";
    case "ended": {
      const facts = [
        state.ended !== "failed"
          ? "녹화 끝남"
          : state.versions
            ? "녹화가 중간에 끊겼어요"
            : "녹화하지 못했어요",
      ];
      if (state.unfinalized) facts.push(`정리하지 못한 녹화 구간 ${state.unfinalized}개`);
      return joinFacts(facts);
    }
    case "missed":
      return misses[state.reason];
    case "cancelled":
      return "녹화 취소됨";
    default: {
      const _exhaustive: never = state;
      return _exhaustive;
    }
  }
}

/** What the status of a recording leaves out, for a tooltip. */
export function recordingDetail(state: RecordingStateDto) {
  switch (state.state) {
    case "recording": {
      const late = describeDelay(state.delay);
      const gaps =
        state.gaps.length > 0 && `빠진 방송 구간 ${state.gaps.map(describeGap).join(", ")}`;
      return [late, gaps].filter(Boolean).join(" · ") || undefined;
    }
    case "ended":
    case "missed":
      return describeRecording(state);
    case "waiting":
    case "finalizing":
    case "cancelled":
      return undefined;
    default: {
      const _exhaustive: never = state;
      return _exhaustive;
    }
  }
}
