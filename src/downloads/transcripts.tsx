import { createContext, Show, useContext } from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type { ItemId, SummaryJob, TranscriptJob } from "../desktop/bindings";
import { MenuItem } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { AgainLabel } from "./again-label";
import type { DownloadsSource } from "./source";

/** The source that item menus read results from and transcribe with. */
export const Transcripts = createContext<DownloadsSource>();

async function transcribe(source: DownloadsSource, item: ItemId) {
  try {
    await source.transcribe(item);
    toast.success("다운로드에서 진행 상황을 확인하세요.");
  } catch {
    toast.error("스크립트 생성을 시작하지 못했어요.");
  }
}

/** `generated` once a run succeeded. */
export function TranscriptMenuItem(props: { item: ItemId; generated: boolean | undefined }) {
  const source = useContext(Transcripts);
  return (
    <MenuItem icon="captions" onSelect={() => source && void transcribe(source, props.item)}>
      <AgainLabel done={props.generated} first="스크립트 생성" again="스크립트 다시 생성" />
    </MenuItem>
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

/** How far a run is. Nothing once it ended. */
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
    case "failed":
    case "cancelled":
      return undefined;
  }
}
