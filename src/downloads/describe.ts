import type {
  FailureReason,
  DownloadStatusDto,
  LanguageModel,
  PartDto,
  PromotionStateDto,
} from "../desktop/bindings";
import { bytes, modelSize } from "../import/format";
import { knownCause } from "../ui/error-text";
import { formatWhen } from "../ui/format";

export const parts: Record<PartDto, string> = {
  video: "영상",
  audio: "오디오",
  captions: "자막",
};

/** What went wrong, and what the person can do about it where Fermata does not try again itself. */
const failures: Record<FailureReason, { cause: string; advice?: string }> = {
  missingTool: { cause: "앱에 포함된 다운로드 도구가 없어요" },
  notYoutube: { cause: "YouTube 영상이 아니에요" },
  station: { cause: "방송국(Station)은 저장하지 않아요" },
  alreadySaving: { cause: "이미 다운로드하고 있어요" },
  notReady: { cause: "방송 중이거나 처리 중이에요", advice: "나중에 다시 시도하세요" },
  limited: { cause: "YouTube가 요청을 제한했어요", advice: "잠시 뒤 다시 시도하세요" },
  botCheck: { cause: "YouTube가 로봇 확인을 요구했어요", advice: "잠시 뒤 다시 시도하세요" },
  expired: { cause: "YouTube 로그인이 만료됐어요", advice: "설정에서 다시 로그인하세요" },
  // A save without an account waits for one instead of failing, so this account may not watch it.
  signInRequired: { cause: "로그인한 계정으로는 볼 수 없는 영상이에요" },
  unavailable: { cause: "볼 수 없는 영상이에요" },
  formatUnavailable: { cause: "고른 화질이 없어요" },
  outdated: {
    cause: "다운로드 도구가 오래됐어요",
    advice: "설정에서 다운로드 도구를 업데이트하세요",
  },
  mergeFailed: { cause: "영상과 소리를 합치지 못했어요" },
  transient: { cause: "다운로드하지 못했어요", advice: "다시 시도하세요" },
  noMedia: { cause: "파일을 다운로드하지 못했어요" },
  storage: { cause: "아카이브에 저장하지 못했어요" },
  missingAttachments: { cause: "자막이나 썸네일을 다운로드하지 못했어요" },
  // A chat failure can follow a saved version, so these point to saving chat alone.
  noChatReplay: { cause: "채팅 다시보기가 없어요" },
  chatOff: { cause: "YouTube에서 이 영상의 채팅을 꺼 두었어요" },
  chatRejected: {
    cause: "YouTube가 채팅 요청을 거부했어요",
    advice: "영상 메뉴에서 채팅을 다운로드하세요",
  },
  chatLimited: {
    cause: "YouTube가 채팅 요청을 제한했어요",
    advice: "잠시 뒤 영상 메뉴에서 채팅을 다운로드하세요",
  },
  chatNetwork: {
    cause: "채팅을 다운로드하지 못했어요",
    advice: "영상 메뉴에서 채팅을 다운로드하세요",
  },
  chatChanged: { cause: "YouTube 채팅이 바뀌어 읽지 못했어요", advice: "앱을 업데이트하세요" },
};

/** What went wrong, for a place that offers what to do about it. `detail` is the raw error. */
export function causeOf(reason: FailureReason, detail = "") {
  // Windows says why the Archive took no file, such as a full disk.
  return (reason === "storage" && knownCause(detail)) || failures[reason].cause;
}

function megabytes(bytes: number) {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

/** The size of a model, and the memory it uses or the GPU that this PC would need for it. */
export function modelNeeds({ size, memory, lacks }: LanguageModel) {
  const needs =
    lacks === null ? `메모리 ${bytes(memory)}` : `GPU 메모리 ${Math.round(lacks / 1e9)} GB 필요`;
  return `${modelSize(size)} · ${needs}`;
}

/** The percentage of the running part that arrived. `null` while its total is unknown. */
export function received(status: DownloadStatusDto) {
  if (status.state !== "downloading" || !status.size) return null;
  return Math.min(100, Math.floor((status.received / status.size) * 100));
}

/** A promotion that still has something to show. */
export type OpenPromotion = Exclude<PromotionStateDto, { state: "idle" }>;

/** What a promotion does now, without how far it is. */
export function promotionLabel(promotion: OpenPromotion): string {
  if (promotion.state === "waiting") return "다시보기 대기 중";
  if (promotion.state === "replayFailed") return "다시보기 다운로드 실패";
  const version = promotion.version === "post_live" ? "다시보기" : "VOD";
  switch (promotion.state) {
    case "comparing":
    case "applying":
      return "다시보기 정리 중";
    case "saving": {
      const { status } = promotion;
      return status.state === "processing" || status.state === "publishing"
        ? version + " " + describe(status)
        : version + " 다운로드 중";
    }
    default: {
      const _exhaustive: never = promotion;
      return _exhaustive;
    }
  }
}

export function describePromotion(promotion: OpenPromotion) {
  const label = promotionLabel(promotion);
  return promotion.state === "saving" && promotion.status.state === "downloading"
    ? label + " · " + describe(promotion.status)
    : label;
}

/** Why a save waits for a sign-in. */
const blockedCause = (reason: FailureReason) =>
  reason === "signInRequired" ? "로그인해야 볼 수 있는 영상이에요" : causeOf(reason);

/** When a save that failed tries again. */
export function describeRetry(at: string | null) {
  return at && Date.parse(at) > Date.now() ? `${formatWhen(at)}에 다시 시도` : "재시도 대기 중";
}

/** One short line for a video card. */
export function describe(status: DownloadStatusDto): string {
  switch (status.state) {
    case "queued":
      return "다운로드 대기 중";
    case "blocked":
      return blockedCause(status.reason);
    case "retrying":
      return `${causeOf(status.reason, status.detail)} · ${describeRetry(status.at)}`;
    case "preparing":
      return "다운로드 준비 중";
    case "downloading": {
      const share = received(status);
      return `${parts[status.part]} ${share === null ? megabytes(status.received) : share + "%"}`;
    }
    case "processing":
      return "파일 처리 중";
    case "publishing":
      return "아카이브에 저장 중";
    case "chat":
      return "채팅 다운로드 중";
    case "done":
      return "저장됨";
    case "cancelled":
    case "dropped":
      return "취소됨";
    case "failed": {
      const cause = causeOf(status.reason, status.detail);
      const { advice } = failures[status.reason];
      return advice ? `${cause}. ${advice}` : cause;
    }
    default: {
      const _exhaustive: never = status;
      return _exhaustive;
    }
  }
}
