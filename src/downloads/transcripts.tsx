import {
  createContext,
  createMemo,
  createSignal,
  Errored,
  Loading,
  refresh,
  Show,
  useContext,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type { ItemId, SummaryJob, TranscriptJob } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { MenuItem } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import { formatClock } from "../ui/format";
import { apiProblems } from "./api-problems";
import type { DownloadsSource } from "./source";
import styles from "./singing.module.css";

/** The source that item menus transcribe with. */
export const Transcripts = createContext<DownloadsSource>();

export async function transcribe(source: DownloadsSource, item: ItemId) {
  try {
    await source.transcribe(item);
    toast.success("다운로드에서 진행 상황을 확인하세요.");
  } catch {
    toast.error("스크립트 생성을 시작하지 못했어요.");
  }
}

/** `스크립트 생성`, or `스크립트 다시 생성` once a run succeeded. */
export function TranscriptMenuItem(props: { item: ItemId }) {
  const source = useContext(Transcripts);
  const generated = createMemo(() => source?.transcriptGenerated(props.item) ?? false);
  const item = (label: string) => (
    <MenuItem icon="captions" onSelect={() => source && void transcribe(source, props.item)}>
      {label}
    </MenuItem>
  );
  return (
    <Errored fallback={item("스크립트 생성")}>
      <Loading fallback={item("스크립트 생성")}>
        {item(generated() ? "스크립트 다시 생성" : "스크립트 생성")}
      </Loading>
    </Errored>
  );
}

export function ModelProgress(props: { retrying: boolean; percent: number | null }) {
  return (
    <Show
      when={props.retrying}
      fallback={<Progress label="모델 다운로드 중" value={props.percent} />}
    >
      <StatusChip status="queued" label="모델 다운로드 대기" />
    </Show>
  );
}

export function generationProgress(job: TranscriptJob | SummaryJob) {
  const stage = job.stage;
  switch (stage.state) {
    case "queued":
      return <StatusChip status="queued" />;
    case "model":
      return <ModelProgress retrying={stage.retrying} percent={stage.percent} />;
    case "preparing":
      return <StatusChip status="collecting" label="준비 중" />;
    case "segments":
      return (
        <Progress
          label={"요약 중 · " + stage.done + "/" + stage.total}
          value={stage.total ? Math.floor((stage.done * 100) / stage.total) : null}
        />
      );
    case "overview":
      return <StatusChip status="collecting" label="한눈에 정리 중" />;
    case "running": {
      const seconds = stage.seconds ?? 0;
      return (
        <Progress
          label={"인식 중 · " + formatClock(seconds)}
          value={stage.total ? Math.min(99, Math.floor((seconds * 100) / stage.total)) : null}
        />
      );
    }
    case "done":
      return (
        <StatusChip
          status="saved"
          label={"sentences" in stage ? stage.sentences + "문장" : stage.segments + "줄"}
        />
      );
    case "failed":
      return (
        <StatusChip
          status="failed"
          label={"problem" in stage && stage.problem ? apiProblems[stage.problem] : undefined}
        />
      );
    case "cancelled":
      return <StatusChip status="cancelled" />;
  }
}

export function GenerationSwitch(props: {
  label: string;
  read: () => Promise<boolean>;
  save: (on: boolean) => Promise<void>;
}) {
  const enabled = createMemo(() => props.read());
  const [busy, setBusy] = createSignal(false);
  async function change(on: boolean) {
    setBusy(true);
    try {
      await props.save(on);
      await refresh(enabled);
    } catch {
      toast.error("설정을 저장하지 못했어요.");
    } finally {
      setBusy(false);
    }
  }
  return (
    <Errored fallback={<Alert tone="danger" title={props.label + " 설정을 읽지 못했어요."} />}>
      <Loading fallback={<div class={styles.placeholder} />}>
        <Switch label={props.label} checked={enabled()} disabled={busy()} onChange={change} />
      </Loading>
    </Errored>
  );
}
