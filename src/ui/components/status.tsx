import { Show } from "solid-js";
import type { IconName } from "./icon";
import { Icon } from "./icon";
import styles from "./status.module.css";

export type Tone = "live" | "danger" | "warning" | "success" | "info" | "progress" | "neutral";

export const statuses = {
  ready: { tone: "success", icon: "add", label: "새 영상" },
  attach: { tone: "info", icon: "link", label: "영상에 연결" },
  unassigned: { tone: "warning", icon: "warning", label: "채널 미지정" },
  cancelled: { tone: "neutral", icon: "close", label: "취소" },
  importing: { tone: "progress", icon: "loading", label: "가져오는 중" },
  live: { label: "라이브", icon: "record", tone: "live" },
  recording: { label: "녹화 중", icon: "record", tone: "live" },
  recordWaiting: { label: "녹화 예약됨", icon: "waiting", tone: "info" },
  finalizing: { label: "녹화 정리 중", icon: "loading", tone: "progress" },
  missed: { label: "녹화 못 함", icon: "warning", tone: "warning" },
  scheduled: { label: "예정", icon: "calendar", tone: "info" },
  collecting: { label: "수집 중", icon: "loading", tone: "progress" },
  downloading: { label: "다운로드 중", icon: "downloading", tone: "progress" },
  queued: { label: "대기 중", icon: "waiting", tone: "neutral" },
  saved: { label: "저장됨", icon: "saved", tone: "success" },
  signInNeeded: { label: "로그인 필요", icon: "key", tone: "warning" },
  signInExpired: { label: "로그인 만료", icon: "key", tone: "warning" },
  unchecked: { label: "확인 전", icon: "waiting", tone: "neutral" },
  fileMissing: { label: "파일 없음", icon: "fileMissing", tone: "danger" },
  stopped: { label: "멈춤", icon: "warning", tone: "warning" },
  failed: { label: "실패", icon: "error", tone: "danger" },
  recommended: { label: "추천", icon: "star", tone: "info" },
  absent: { label: "없음", icon: "info", tone: "neutral" },
  estimated: { label: "추정", icon: "info", tone: "neutral" },
} satisfies Record<string, { label: string; icon: IconName; tone: Tone }>;

export type Status = keyof typeof statuses;

/** What the badge over a picture says. */
export interface StatusBadge {
  status: Status;
  /** Takes the place of the status's own label. */
  label?: string;
  /** Takes the place of the status's own icon. */
  icon?: IconName;
  /**
   * Draws how far a download is around its icon, from 0 to 100. `null` while the amount of work is
   * unknown.
   */
  progress?: number | null;
  /** Why it is so, for a tooltip. */
  detail?: string;
}

export function StatusChip(props: {
  status: Status;
  count?: number;
  label?: string;
  pill?: boolean;
}) {
  return (
    <Show when={props.count !== 0}>
      <span
        class={styles.chip}
        data-pill={props.pill ? "" : undefined}
        data-tone={statuses[props.status].tone}
      >
        <Icon name={statuses[props.status].icon} size={14} />
        {props.label ?? statuses[props.status].label}
        {props.count === undefined ? "" : " " + props.count}
      </span>
    </Show>
  );
}
