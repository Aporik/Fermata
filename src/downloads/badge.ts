import type { DownloadStatusDto } from "../desktop/bindings";
import type { StatusBadge } from "../ui/components/status";
import { describe, promotionLabel, received, type OpenPromotion } from "./describe";
import { isOver } from "./ended";

type What = "채팅" | "다시보기" | "VOD";

/**
 * What a save says over the picture of its video. It names `what` it saves, except for the video
 * itself. Steps in which a person waits for nothing they know of share one label.
 */
export function saveBadge(status: DownloadStatusDto, what?: What): StatusBadge | undefined {
  const named = (label: string) => (what ? `${what} ${label}` : label);
  const working = (label: string, progress: number | null = null): StatusBadge => ({
    status: "downloading",
    label: named(label),
    ...(what === "채팅" ? { icon: "comment" } : { progress }),
  });
  const share = (percent: number | null) =>
    percent === null ? working("다운로드 중") : working(`${percent}%`, percent);
  switch (status.state) {
    case "queued":
      return { status: "queued", label: named("대기 중") };
    case "retrying":
      return { status: "queued", label: named("재시도 대기"), detail: describe(status) };
    case "blocked":
      if (status.reason === "expired")
        return { status: "signInExpired", label: named("로그인 만료"), detail: describe(status) };
      return {
        status: "signInNeeded",
        label: named("로그인 필요"),
        // The video itself may be saved and play.
        detail: what === "채팅" ? "로그인해야 채팅을 다운로드할 수 있어요" : describe(status),
      };
    case "preparing":
      return working("준비 중");
    case "downloading":
      // Captions come before the video, and take a moment.
      return status.part === "captions" ? working("준비 중") : share(received(status));
    case "chat":
      return share(
        status.length
          ? // A chat can go on after the video ends.
            Math.min(99, Math.floor((status.reached * 100) / status.length))
          : null,
      );
    case "processing":
    case "publishing":
      return working("마무리 중");
    case "failed":
      return isOver(status)
        ? { status: "absent", label: named("없음"), detail: describe(status) }
        : { status: "failed", label: named("실패"), detail: describe(status) };
    case "done":
    case "cancelled":
    case "dropped":
      return undefined;
    default: {
      const _exhaustive: never = status;
      return _exhaustive;
    }
  }
}

export function promotionBadge(promotion: OpenPromotion): StatusBadge | undefined {
  switch (promotion.state) {
    case "waiting":
      return { status: "queued", label: promotionLabel(promotion) };
    case "replayFailed":
      return { status: "failed", label: "다시보기 실패", detail: promotion.error ?? undefined };
    case "saving":
      return saveBadge(promotion.status, promotion.version === "post_live" ? "다시보기" : "VOD");
    case "comparing":
    case "applying":
      return { status: "downloading", label: promotionLabel(promotion), progress: null };
    default: {
      const _exhaustive: never = promotion;
      return _exhaustive;
    }
  }
}
