import type {
  CheckDto,
  GapDto,
  Miss,
  OriginDto,
  PromotionDto,
  RangeDto,
  RecordingStateDto,
  SettleReason,
  Stage,
  TrashReasonDto,
  VersionDto,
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

export const stages: Record<Stage, string> = {
  post_live: "방송 직후 다시보기",
  vod: "VOD",
};

export const settleReasons: Record<SettleReason, string> = {
  vod_compared: "VOD 비교를 마쳤어요",
  unavailable: "영상이 비공개로 바뀌거나 삭제됐어요",
  unprocessed: "방송이 끝나고 7일 안에 VOD가 나오지 않았어요",
  unarchived: "YouTube가 12시간이 넘는 방송을 보관하지 않았어요",
  requested: "직접 확정했어요",
};

export const trashReasons: Record<TrashReasonDto, string> = {
  covered: "새 버전에 내용이 모두 있어요",
  excerpted: "다른 버전에 없던 구간은 발췌로 남겼어요",
  requested: "직접 버렸어요",
};

const misses: Record<Miss, string> = {
  never_aired: "방송이 시작되지 않았어요",
  ended: "녹화를 시작하기 전에 방송이 끝났어요",
  post_live: "녹화를 시작하기 전에 방송이 끝났어요",
  private: "방송이 비공개로 바뀌었어요",
  deleted: "방송이 삭제됐어요",
};

/** Defects are what a comparison found, so their wording may be definite. */
const defects: Record<string, string> = {
  missing_start: "시작 부분이 없어요",
  missing_end: "끝부분이 없어요",
  cut: "잘린 구간",
  reorder: "순서가 바뀐 구간",
  silence: "소리가 없는 구간",
  mismatch: "소리가 다른 구간",
};

/**
 * Why a comparison could not tell. None of these says that anything was lost or muted, since
 * nothing was proven.
 */
const uncertainReasons: Record<string, string> = {
  shorter: "새 버전이 녹화된 소리보다 짧아요",
  low_match: "일치하는 소리가 적어요",
  no_sound: "비교할 소리가 없어요",
  no_alignment: "두 버전의 위치를 맞추지 못했어요",
  unplaced: "녹화의 방송 시각 정보가 파일과 맞지 않아요",
  decode: "파일을 읽지 못했어요",
  time_limit: "비교가 시간 제한을 넘었어요",
  cancelled: "비교가 중단됐어요",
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
export function range(range: RangeDto | GapDto) {
  const [start, end] = "from" in range ? [range.from, range.to] : [range.start, range.end];
  return `${point(start)}–${point(end)}`;
}

export function ranges(list: RangeDto[]) {
  return list.map(range).join(", ");
}

const clock = new Intl.DateTimeFormat("ko-KR", { timeStyle: "short" });
const day = new Intl.DateTimeFormat("ko-KR", { dateStyle: "medium", timeStyle: "short" });

export function when(at: string) {
  const date = new Date(at);
  return date.toDateString() === new Date().toDateString() ? clock.format(date) : day.format(date);
}

/** Days until `expires`, counting a started day as whole. */
export function daysLeft(expires: string, now = Date.now()) {
  return Math.max(0, Math.ceil((new Date(expires).getTime() - now) / 86_400_000));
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

/** One short line for a video card. */
export function describeRecording(state: RecordingStateDto): string {
  switch (state.state) {
    case "waiting":
      return state.next ? `${when(state.next)}에 다시 확인` : "라이브 시작을 기다려요";
    case "recording": {
      const facts: string[] = [];
      if (state.delay !== null)
        facts.push(
          state.delay > 0 ? `방송 시작 ${span(state.delay)} 뒤 녹화 시작` : "방송 시작과 함께 녹화",
        );
      if (state.gaps.length) facts.push(`빠진 구간 ${state.gaps.length}곳`);
      return facts.join(" · ") || "녹화 중";
    }
    case "finalizing":
      return "버전으로 정리하는 중";
    case "ended": {
      const facts = [
        state.ended !== "failed"
          ? "녹화 끝남"
          : state.versions
            ? "녹화가 중간에 끊겼어요"
            : "녹화하지 못했어요",
        `버전 ${state.versions}개`,
      ];
      if (state.unfinalized) facts.push(`정리하지 못한 파트 ${state.unfinalized}개`);
      return facts.join(" · ");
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

/** The broadcast ranges no part holds and the reconnects, for a tooltip. */
export function recordingDetail(state: RecordingStateDto) {
  if (state.state !== "recording") return undefined;
  const facts: string[] = [];
  if (state.gaps.length) facts.push(`빠진 방송 구간 ${state.gaps.map(range).join(", ")}`);
  if (state.part > 1) facts.push(`다시 연결 ${state.part - 1}번`);
  return facts.join(" · ") || undefined;
}

/** The checks that could not tell, of which both versions are still whole. */
export function reviewChecks(promotion: PromotionDto) {
  const listed = new Set(promotion.versions.map((version) => version.id));
  return promotion.checks.filter(
    (check) =>
      check.verdict === "uncertain" && listed.has(check.candidate) && listed.has(check.against),
  );
}

export function version(promotion: PromotionDto, id: string): VersionDto | undefined {
  return promotion.versions.find((version) => version.id === id);
}

/** Names a version by its origin, also once it went to the trash. */
function name(promotion: PromotionDto, id: string) {
  const origin =
    version(promotion, id)?.origin ??
    promotion.trash.find((discarded) => discarded.version === id)?.origin;
  return origin ? origins[origin] : "이전 버전";
}

/** Why a check could not tell, in plain words. */
export function uncertainReason(check: CheckDto) {
  const reasons = check.reasons.map((kind) => {
    const text = uncertainReasons[kind] ?? kind;
    return kind === "low_match" && check.matchRate !== null
      ? `${text} (${Math.round(check.matchRate * 100)}%)`
      : text;
  });
  return reasons.length ? reasons.join(" · ") : "비교로 판단하지 못했어요";
}

export function defect(kind: string) {
  return defects[kind] ?? kind;
}

/** The latest verdict as a title and a sentence. Only a proven outcome reads as definite. */
export function verdict(promotion: PromotionDto, check: CheckDto) {
  const candidate = name(promotion, check.candidate);
  const against = name(promotion, check.against);
  const applying = check.outcome === null ? " 결과를 적용하는 중이에요." : "";
  switch (check.verdict) {
    case "equivalent":
      return {
        tone: "info" as const,
        icon: "saved" as const,
        title: "새 버전에 내용이 모두 있어요",
        body:
          `${candidate}에 ${against}의 소리가 모두 있는 것을 확인했어요.` +
          (check.outcome === "covered" ? " 이전 버전은 휴지통으로 옮겼어요." : "") +
          applying,
      };
    case "defects":
      return {
        tone: "warning" as const,
        icon: "warning" as const,
        title: "두 버전이 서로 달라요",
        body:
          `${against} 기준으로 ${candidate}에서 아래 차이를 찾았어요.` +
          (check.outcome === "excerpted"
            ? " 대표 버전에 없는 구간은 발췌로 남기고 나머지는 휴지통으로 옮겼어요."
            : check.outcome === "kept_both"
              ? " 두 버전을 모두 그대로 보존했어요."
              : "") +
          applying,
      };
    case "uncertain":
      return {
        tone: "info" as const,
        icon: "info" as const,
        title: "비교로 판단하지 못했어요",
        body:
          "두 버전을 모두 그대로 보존했어요. 빠지거나 음소거된 구간이 확인된 것은 아니에요." +
          applying,
      };
    default: {
      const _exhaustive: never = check.verdict;
      return _exhaustive;
    }
  }
}
