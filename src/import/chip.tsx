import { Icon, type IconName } from "../ui/components/icon";
import type { Tone } from "../ui/components/status";
import styles from "./import-screen.module.css";

const chips = {
  ready: { tone: "success", icon: "add", label: "새 항목" },
  attach: { tone: "info", icon: "link", label: "항목에 연결" },
  warning: { tone: "warning", icon: "warning", label: "채널 미지정" },
  cancelled: { tone: "neutral", icon: "close", label: "취소" },
  importing: { tone: "progress", icon: "loading", label: "가져오는 중" },
  failed: { tone: "danger", icon: "error", label: "실패" },
} satisfies Record<string, { tone: Tone; icon: IconName; label: string }>;

export function Chip(props: { kind: keyof typeof chips; count?: number; label?: string }) {
  const chip = () => chips[props.kind];
  return (
    <span class={styles.chip} data-tone={chip().tone}>
      <Icon name={chip().icon} size={15} />
      {props.label ?? chip().label}
      {props.count === undefined ? "" : " " + props.count}
    </span>
  );
}
