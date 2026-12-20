import {
  createContext,
  createMemo,
  createSignal,
  Errored,
  Loading,
  refresh,
  useContext,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type { ItemId, TranscriptJob } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { MenuItem } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import { formatClock } from "../ui/format";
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

/** `스크립트 생성`, or `다시 생성` once a run succeeded. */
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
        {item(generated() ? "다시 생성" : "스크립트 생성")}
      </Loading>
    </Errored>
  );
}

export function transcriptProgress(job: TranscriptJob) {
  const stage = job.stage;
  switch (stage.state) {
    case "queued":
      return <StatusChip status="queued" />;
    case "model":
      return stage.retrying ? (
        <StatusChip status="queued" label="모델 다운로드 대기" />
      ) : (
        <StatusChip status="downloading" label="모델 다운로드 중" />
      );
    case "preparing":
      return <StatusChip status="collecting" label="준비 중" />;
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
      return <StatusChip status="saved" label={stage.segments + "줄"} />;
    case "failed":
      return <StatusChip status="failed" />;
    case "cancelled":
      return <StatusChip status="cancelled" />;
  }
}

export function TranscriptSwitch(props: { source: DownloadsSource }) {
  const enabled = createMemo(() => props.source.automaticTranscription());
  const [busy, setBusy] = createSignal(false);
  async function change(on: boolean) {
    setBusy(true);
    try {
      await props.source.setAutomaticTranscription(on);
      await refresh(enabled);
    } catch {
      toast.error("설정을 저장하지 못했어요.");
    } finally {
      setBusy(false);
    }
  }
  return (
    <Errored fallback={<Alert tone="danger" title="스크립트 설정을 읽지 못했어요." />}>
      <Loading fallback={<div class={styles.placeholder} />}>
        <Switch
          label="스크립트 자동 생성"
          checked={enabled()}
          disabled={busy()}
          onChange={change}
        />
      </Loading>
    </Errored>
  );
}
