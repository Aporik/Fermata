import { For, Show } from "solid-js";
import type { EntryId, ImportStatus } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { Icon } from "../ui/components/icon";
import { formatClock } from "../ui/format";
import type { Batch } from "./batch";
import { mediaIcon } from "./format";
import { Failure } from "./entry-table";
import styles from "./import-screen.module.css";

/** Pixels a row on one line is tall. */
const ROW = 48;

function step(status: ImportStatus) {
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

export function BatchProgress(props: { batch: Batch; onCancel: (entry: EntryId | null) => void }) {
  const progress = () => props.batch.progress;
  return (
    <section class={styles.running}>
      <div class={styles.hero}>
        <div class={styles.overall}>
          <Progress
            value={Math.floor((100 * progress().ended) / props.batch.total)}
            label={progress().ended + " / " + props.batch.total + "개 처리"}
          />
          <Button variant="outline" icon="close" onClick={() => props.onCancel(null)}>
            전체 취소
          </Button>
        </div>
        <div class={styles.current}>
          <Show
            when={progress().active}
            fallback={<Progress value={null} label="가져오기 준비 중" />}
          >
            {(job) => (
              <>
                <Icon name={mediaIcon(job().entry.media)} size={24} />
                <div class={styles.text}>
                  <strong>{job().entry.title}</strong>
                  <p>
                    {job().channel}
                    {job().entry.verdict.kind === "attach" ? " · 기존 영상 연결" : ""}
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
                <Progress label={step(job().status).label} value={step(job().status).value} />
              </>
            )}
          </Show>
        </div>
      </div>
      <div class={styles.history}>
        <header>
          <h2>처리 내역</h2>
          <StatusChip status="failed" count={progress().failed} />
          <StatusChip status="cancelled" count={progress().cancelled} />
        </header>
        <div class={styles.record}>
          <span>파일 이름</span>
          <span>채널</span>
          <span>처리 결과</span>
        </div>
        <For each={progress().blocks} keyed={(block) => block[block.length - 1].entry.id}>
          {(block) => (
            <div
              class={styles.block}
              style={{ "contain-intrinsic-height": `${block().length * ROW}px` }}
            >
              <For each={block()}>
                {({ entry, channel, status }) => (
                  <div class={styles.record}>
                    <strong>
                      <Icon name={mediaIcon(entry.media)} />
                      <span class={styles.title}>{entry.title}</span>
                    </strong>
                    <span class={styles.title}>{channel}</span>
                    {status.state === "failed" ? (
                      <Failure status={status} />
                    ) : status.state === "cancelled" ? (
                      <StatusChip status="cancelled" label="취소됨" />
                    ) : entry.verdict.kind === "attach" ? (
                      <StatusChip status="attach" label="연결 완료" />
                    ) : (
                      <StatusChip status="saved" label="저장 완료" />
                    )}
                  </div>
                )}
              </For>
            </div>
          )}
        </For>
      </div>
    </section>
  );
}
