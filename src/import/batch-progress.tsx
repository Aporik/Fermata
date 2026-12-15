import { For, Show, createMemo } from "solid-js";
import type {
  EntryId,
  ImportChannel,
  ImportPlan,
  ImportStatus,
  PlanGroup,
} from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { Icon } from "../ui/components/icon";
import { formatClock } from "../ui/format";
import { channelName, terminal, type Statuses } from "./plan";
import { mediaIcon, bytes } from "./format";
import { Failure } from "./entry-table";
import styles from "./import-screen.module.css";
function progress(status: ImportStatus) {
  if (status.state !== "copying")
    return {
      label: status.state === "probing" ? "파일 확인 중" : "아카이브에 저장 중",
      value: null,
    };
  const clock = (ms: number) => formatClock(ms / 1000);
  const total = status.durationMs;
  return {
    label: "복사 중 · " + clock(status.positionMs) + (total ? " / " + clock(total) : ""),
    value: total ? Math.min(100, (status.positionMs / total) * 100) : null,
  };
}

export interface Batch {
  id: number;
  plan: ImportPlan;
  groups: PlanGroup[];
  statuses: Statuses;
}
export function BatchProgress(props: {
  batch: Batch;
  channels: ImportChannel[];
  onCancel: (entry: EntryId | null) => void;
}) {
  const jobs = createMemo(() =>
    props.batch.groups.flatMap((group) =>
      group.entries.map((entry) => ({ entry, channel: channelName(group.target, props.channels) })),
    ),
  );
  const status = (id: number) => props.batch.statuses[id];
  const active = createMemo(() => {
    for (const job of jobs()) {
      const s = status(job.entry.id);
      if (s && s.state !== "queued" && !terminal(s)) return { ...job, status: s };
    }
  });
  const history = createMemo(() =>
    jobs()
      .filter((job) => terminal(status(job.entry.id)))
      .reverse(),
  );
  const count = (state: ImportStatus["state"]) =>
    history().filter((job) => status(job.entry.id)?.state === state).length;
  return (
    <section class={styles.running}>
      <h2>파일을 가져오고 있어요</h2>
      <div class={styles.hero}>
        <div class={styles.overall}>
          <Progress
            value={Math.floor((100 * history().length) / jobs().length)}
            label={history().length + " / " + jobs().length + "개 처리"}
          />
          <Button variant="outline" icon="close" onClick={() => props.onCancel(null)}>
            전체 취소
          </Button>
        </div>
        <div class={styles.current}>
          <Show when={active()} fallback={<Progress value={null} label="가져오기 준비 중" />}>
            {(job) => (
              <>
                <Icon name={mediaIcon(job().entry.media)} size={24} />
                <div class={styles.text}>
                  <strong>{job().entry.title}</strong>
                  <p>
                    {job().channel} ·{" "}
                    {job().entry.verdict.kind === "attach" ? "기존 항목 연결" : "새로 저장"}
                  </p>
                </div>
                <Button
                  icon="close"
                  size="sm"
                  variant="outline"
                  disabled={job().status.state === "publishing"}
                  onClick={() => props.onCancel(job().entry.id)}
                >
                  이 파일 취소
                </Button>
                <Progress
                  label={progress(job().status).label}
                  value={progress(job().status).value}
                />
              </>
            )}
          </Show>
        </div>
      </div>
      <div class={styles.history}>
        <header>
          <h3>처리 내역</h3>
          <span>{history().length}</span>
          <StatusChip status="saved" label="완료" count={count("done")} />
          <StatusChip status="failed" count={count("failed")} />
          <StatusChip status="cancelled" count={count("cancelled")} />
        </header>
        <div class={styles.record}>
          <span>파일 이름</span>
          <span>채널</span>
          <span>크기</span>
          <span>처리 결과</span>
        </div>
        <For each={history()}>
          {(job) => {
            const failure = () => {
              const s = status(job.entry.id);
              return s?.state === "failed" ? s : undefined;
            };
            return (
              <div class={styles.record}>
                <strong>
                  <Icon name={mediaIcon(job.entry.media)} />
                  <span class={styles.title}>{job.entry.title}</span>
                </strong>
                <span class={styles.title}>{job.channel}</span>
                <span>{bytes(job.entry.size)}</span>
                <Show
                  when={failure()}
                  fallback={
                    <StatusChip
                      status={
                        status(job.entry.id)?.state === "cancelled"
                          ? "cancelled"
                          : job.entry.verdict.kind === "attach"
                            ? "attach"
                            : "saved"
                      }
                      label={
                        status(job.entry.id)?.state === "cancelled"
                          ? "취소됨"
                          : job.entry.verdict.kind === "attach"
                            ? "연결 완료"
                            : "저장 완료"
                      }
                    />
                  }
                >
                  {(s) => <Failure status={s()} />}
                </Show>
              </div>
            );
          }}
        </For>
      </div>
    </section>
  );
}
