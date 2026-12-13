import type { IconName } from "./icon";
import { Icon } from "./icon";
import styles from "./status.module.css";

export type Tone = "live" | "danger" | "warning" | "success" | "info" | "progress" | "neutral";

export const statuses = {
  live: { label: "라이브", icon: "record", tone: "live" },
  recording: { label: "녹화 중", icon: "record", tone: "live" },
  scheduled: { label: "예정", icon: "calendar", tone: "info" },
  collecting: { label: "수집 중", icon: "loading", tone: "progress" },
  downloading: { label: "다운로드 중", icon: "downloading", tone: "progress" },
  queued: { label: "대기 중", icon: "waiting", tone: "neutral" },
  saved: { label: "보존됨", icon: "saved", tone: "success" },
  signInNeeded: { label: "로그인 필요", icon: "key", tone: "warning" },
  fileMissing: { label: "파일 없음", icon: "fileMissing", tone: "danger" },
  failed: { label: "실패", icon: "error", tone: "danger" },
} satisfies Record<string, { label: string; icon: IconName; tone: Tone }>;

export type Status = keyof typeof statuses;

export function StatusChip(props: { status: Status }) {
  return (
    <span class={styles.chip} data-tone={statuses[props.status].tone}>
      <Icon name={statuses[props.status].icon} size={14} />
      {statuses[props.status].label}
    </span>
  );
}
