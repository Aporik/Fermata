import type {
  FailureReason,
  DownloadStatusDto,
  LanguageModel,
  PartDto,
  PromotionStateDto,
} from "../desktop/bindings";
import { bytes, modelSize } from "../import/format";

const parts: Record<PartDto, string> = {
  video: "영상",
  audio: "오디오",
  captions: "자막",
};

const failures: Record<FailureReason, string> = {
  missingTool: "앱에 포함된 다운로드 도구가 없어요",
  notYoutube: "YouTube 항목이 아니에요",
  alreadySaving: "이미 저장하고 있어요",
  notReady: "방송 중이거나 처리 중이에요. 나중에 다시 저장하세요",
  limited: "YouTube가 요청을 제한했어요. 잠시 뒤 다시 저장하세요",
  botCheck: "YouTube가 로봇 확인을 요구했어요. 잠시 뒤 다시 저장하세요",
  expired: "YouTube 로그인이 만료됐어요. 설정에서 다시 로그인하세요",
  signInRequired: "로그인해야 볼 수 있는 영상이에요. 설정에서 로그인하세요",
  unavailable: "볼 수 없는 영상이에요",
  formatUnavailable: "고른 화질이 없어요",
  outdated: "yt-dlp가 오래되었어요. 설정에서 yt-dlp를 확인하세요",
  mergeFailed: "영상과 소리를 합치지 못했어요",
  transient: "다운로드하지 못했어요. 다시 저장하세요",
  noMedia: "yt-dlp가 파일을 남기지 않았어요",
  storage: "Archive에 저장하지 못했어요",
  missingAttachments: "자막이나 썸네일을 받지 못했어요",
  // A chat failure can follow a saved version, so these point to saving chat alone.
  noChatReplay: "채팅 다시보기가 없어요",
  chatOff: "YouTube에서 이 영상의 채팅을 꺼 두었어요",
  chatRejected: "YouTube가 채팅 요청을 거부했어요. 전체 채팅 저장으로 다시 받으세요",
  chatLimited: "YouTube가 채팅 요청을 제한했어요. 잠시 뒤 전체 채팅 저장으로 다시 받으세요",
  chatNetwork: "채팅을 받지 못했어요. 전체 채팅 저장으로 다시 받으세요",
  chatChanged: "YouTube 채팅이 바뀌어 읽지 못했어요. 앱을 업데이트하세요",
};

function megabytes(bytes: number) {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

function clock(at: string) {
  return new Date(at).toLocaleString("ko-KR", {
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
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

export function describePromotion(promotion: OpenPromotion): {
  label: string;
  value: number | null;
} {
  if (promotion.state === "waiting") return { label: "다시보기 대기 중", value: null };
  const version = promotion.version === "post_live" ? "다시보기" : "VOD";
  switch (promotion.state) {
    case "comparing":
      return { label: version + " 비교 중", value: null };
    case "applying":
      return { label: version + " 적용 중", value: null };
    case "saving": {
      const { status } = promotion;
      if (status.state === "processing" || status.state === "publishing")
        return { label: version + " " + describe(status), value: null };
      const label = version + " 다운로드 중";
      if (status.state !== "downloading") return { label, value: null };
      return { label: label + " · " + describe(status), value: received(status) };
    }
    default: {
      const _exhaustive: never = promotion;
      return _exhaustive;
    }
  }
}

/** One short line for a video card and Downloads. */
export function describe(status: DownloadStatusDto): string {
  switch (status.state) {
    case "queued":
      return "저장 대기 중";
    case "blocked":
      return `${failures[status.reason]} · 로그인하면 다시 시도`;
    case "retrying":
      return status.at && Date.parse(status.at) > Date.now()
        ? `${failures[status.reason]} · ${clock(status.at)}에 다시 시도`
        : `${failures[status.reason]} · 재시도 대기 중`;
    case "preparing":
      return "저장 준비 중";
    case "downloading": {
      const share = received(status);
      return `${parts[status.part]} ${share === null ? megabytes(status.received) : share + "%"}`;
    }
    case "processing":
      return "파일 처리 중";
    case "publishing":
      return "Archive에 저장 중";
    case "chat":
      return "채팅 저장 중";
    case "done":
      return "저장됨";
    case "cancelled":
      return "취소됨";
    case "failed":
      return failures[status.reason];
    default: {
      const _exhaustive: never = status;
      return _exhaustive;
    }
  }
}
