import { createSignal, Show } from "solid-js";
import type { ModelState } from "../desktop/bindings";
import { modelReceived, modelSize } from "../import/format";
import { IconButton } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { Icon } from "../ui/components/icon";
import styles from "./model-file.module.css";
import type { ControlId } from "./target";

type Download = Extract<ModelState, { kind: "downloading" }>;

export const downloadOf = (state: ModelState) => (state.kind === "downloading" ? state : undefined);

export function DownloadNote(props: { size: number; download: Download }) {
  return (
    <Show
      when={!props.download.retrying}
      fallback={
        <span class={styles.failed} data-tone="warning">
          <Icon name="refresh" size={14} />
          <span>다운로드하지 못했어요 · 잠시 후 다시 시도해요</span>
        </span>
      }
    >
      <Show when={props.download.percent !== null} fallback="준비 중">
        <span class={styles.received}>
          {modelReceived(props.size, props.download.percent ?? 0)}
        </span>
        {` / ${modelSize(props.size)} · ${props.download.percent}%`}
      </Show>
    </Show>
  );
}

/** Circles the button of a download. The app does not tell a wait from a check of the file. */
function Ring(props: { name: string; download: Download }) {
  const spins = () => !props.download.retrying && props.download.percent === null;
  return (
    <span
      class={styles.ring}
      role="progressbar"
      aria-label={`${props.name} 다운로드`}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={props.download.percent ?? undefined}
      aria-valuetext={props.download.retrying ? "다시 시도 대기 중" : undefined}
      aria-busy={spins() ? "true" : undefined}
    >
      <svg viewBox="0 0 28 28" aria-hidden="true">
        <circle cx="14" cy="14" r="13" />
        <Show when={!props.download.retrying}>
          <circle
            class={styles.arc}
            cx="14"
            cy="14"
            r="13"
            pathLength="100"
            data-indeterminate={spins() ? "" : undefined}
            style={{ "--share": props.download.percent ?? 25 }}
          />
        </Show>
      </svg>
    </span>
  );
}

const fileActions = {
  absent: { label: "다운로드", icon: "download" },
  downloading: { label: "다운로드 취소", icon: "close" },
  installed: { label: "삭제", icon: "trash" },
} as const;

/** One button through every state, so it keeps the focus. */
export function FileButton(props: {
  id?: ControlId;
  model: { name: string; size: number; state: ModelState };
  /** Another change is being saved, which a download waits for. */
  busy?: boolean;
  /** It cannot be downloaded now. */
  blocked?: boolean;
  onDownload: () => Promise<void>;
  onCancel: () => Promise<void>;
  onRemove: () => Promise<void>;
}) {
  const action = () => fileActions[props.model.state.kind];
  const [acting, setActing] = createSignal(false);
  /** The pressed button stays enabled, as a disabled one loses the focus. */
  const disabled = () =>
    props.model.state.kind === "absent" && (props.blocked || (props.busy && !acting()));
  async function press() {
    if (acting()) return;
    setActing(true);
    await act();
    setActing(false);
  }
  async function act() {
    const { name, size, state } = props.model;
    if (state.kind === "absent") return props.onDownload();
    if (state.kind === "downloading") return props.onCancel();
    const agreed = await confirm({
      title: `${name} 모델을 삭제할까요?`,
      description: `${modelSize(size)}를 다시 다운로드해야 쓸 수 있어요.`,
      confirmLabel: "삭제",
      danger: true,
    });
    if (agreed) await props.onRemove();
  }
  return (
    <span class={styles.button}>
      <IconButton
        id={props.id}
        size="sm"
        variant="secondary"
        icon={action().icon}
        label={`${props.model.name} ${action().label}`}
        hint={action().label}
        disabled={disabled()}
        onClick={() => void press()}
      />
      <Show when={downloadOf(props.model.state)}>
        {(download) => <Ring name={props.model.name} download={download()} />}
      </Show>
    </span>
  );
}
