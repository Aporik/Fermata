import { createMemo, Errored, For, Loading, onSettled, refresh, Show, useContext } from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type { SingingJob } from "../desktop/bindings";
import type { OrganizeSource } from "../organize/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Page, Panel } from "../ui/layout/panel";
import { describe } from "./describe";
import type { Downloads } from "./downloads";
import { Singing } from "./singing";
import type { DownloadsSource } from "./source";
import styles from "./singing.module.css";

function progress(job: SingingJob) {
  const stage = job.stage;
  switch (stage.state) {
    case "queued":
      return <StatusChip status="queued" />;
    case "preparing":
      return <StatusChip status="collecting" label="분석 준비 중" />;
    case "fetching":
      return (
        <Progress
          label="오디오 다운로드"
          value={stage.fraction === null ? null : Math.min(100, Math.round(stage.fraction * 100))}
        />
      );
    case "running":
      return (
        <Progress
          label={"분석 중 · " + formatClock(stage.seconds ?? 0)}
          value={
            job.duration
              ? Math.min(99, Math.floor(((stage.seconds ?? 0) * 100) / job.duration))
              : null
          }
        />
      );
    case "failed":
      return <StatusChip status="failed" />;
    case "cancelled":
      return <StatusChip status="cancelled" />;
    case "done":
      return <StatusChip status="saved" label={"노래 구간 " + stage.songs + "개"} />;
  }
}

export function DownloadsScreen(props: {
  downloads: Downloads;
  source: DownloadsSource;
  organize: OrganizeSource;
}) {
  const open = useContext(Singing);
  const jobs = createMemo(() => props.source.singingJobs());
  const saves = createMemo(() => {
    const items = props.downloads.items();
    return items.length ? props.organize.items(items) : [];
  });
  onSettled(() => {
    const timer = setInterval(() => void refresh(jobs), 1000);
    return () => clearInterval(timer);
  });
  async function cancel(job: SingingJob) {
    try {
      await props.source.cancelSinging(job.item);
      void refresh(jobs);
    } catch {
      toast.error("분석을 취소하지 못했어요.");
    }
  }
  return (
    <Panel>
      <Page>
        <PageTitle>다운로드</PageTitle>
        <Errored fallback={<Alert tone="danger" title="작업을 읽지 못했어요." />}>
          <Loading fallback={<div class={styles.placeholder} />}>
            <Show
              when={jobs().length + saves().length > 0}
              fallback={
                <Empty icon="download" title="진행 중인 작업이 없어요">
                  영상 저장과 노래 구간 분석이 여기에 표시돼요.
                </Empty>
              }
            >
              <Show when={saves().length}>
                <section class={styles.content}>
                  <SectionHead>영상 저장</SectionHead>
                  <For each={saves()}>
                    {(item) => (
                      <Show when={props.downloads.status(item.id)}>
                        {(status) => (
                          <div class={styles.job}>
                            <div class={styles.info}>
                              <strong>{item.title}</strong>
                              {describe(status())}
                            </div>
                            <Show when={status().state !== "failed"}>
                              <Button
                                disabled={status().state === "publishing"}
                                onClick={() => props.downloads.cancel(item.id)}
                              >
                                취소
                              </Button>
                            </Show>
                          </div>
                        )}
                      </Show>
                    )}
                  </For>
                </section>
              </Show>
              <Show when={jobs().length}>
                <section class={styles.content}>
                  <SectionHead>노래 구간 분석</SectionHead>
                  <For each={jobs()} keyed={(job) => job.item}>
                    {(job) => (
                      <div class={styles.job}>
                        <div class={styles.info}>
                          <strong>{job().title}</strong>
                          {progress(job())}
                        </div>
                        <Show
                          when={["done", "cancelled", "failed"].includes(job().stage.state)}
                          fallback={
                            <Button size="sm" variant="outline" onClick={() => cancel(job())}>
                              취소
                            </Button>
                          }
                        >
                          <Button size="sm" onClick={() => open?.(job())}>
                            {job().stage.state === "done" ? "결과 보기" : "다시 분석"}
                          </Button>
                        </Show>
                      </div>
                    )}
                  </For>
                </section>
              </Show>
            </Show>
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}
