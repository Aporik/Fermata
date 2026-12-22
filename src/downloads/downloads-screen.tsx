import {
  createMemo,
  Errored,
  For,
  Loading,
  Match,
  onSettled,
  refresh,
  Repeat,
  Show,
  Switch,
  useContext,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type { DownloadStatusDto, SingingJob, SummaryJob, TranscriptJob } from "../desktop/bindings";
import type { Live } from "../live/live";
import type { OrganizeSource } from "../organize/source";
import { Alert } from "../ui/components/alert";
import { Button, ButtonPlace } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Progress } from "../ui/components/progress";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Page, Panel } from "../ui/layout/panel";
import { describe } from "./describe";
import type { Downloads } from "./downloads";
import { Singing } from "./singing";
import type { DownloadsSource } from "./source";
import { itemStep } from "./step";
import { generationProgress, transcribe } from "./transcripts";
import styles from "./singing.module.css";

/** How far a chat replay has read through the broadcast, such as `채팅 42:10 / 1:13:56`. */
function chatProgress(status: DownloadStatusDto) {
  if (status.state !== "chat") return undefined;
  const { reached, length } = status;
  if (length === null) return { label: "채팅 " + formatClock(reached), value: null };
  return {
    label: `채팅 ${formatClock(reached)} / ${formatClock(length)}`,
    value: length > 0 ? Math.min(100, Math.floor((reached * 100) / length)) : null,
  };
}

function progress(job: SingingJob) {
  const stage = job.stage;
  switch (stage.state) {
    case "queued":
      return <StatusChip status="queued" />;
    case "model":
      return (
        <Progress
          label={stage.percent === null ? "모델 준비 중" : "모델 다운로드 중"}
          value={stage.percent}
        />
      );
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
  live: Live;
  source: DownloadsSource;
  organize: OrganizeSource;
}) {
  const open = useContext(Singing);
  const singing = createMemo(() => props.source.singingJobs());
  const hasSinging = () => singing().jobs.length > 0 || singing().prefetch !== null;
  const summaries = createMemo(() => props.source.summaryJobs());
  const transcripts = createMemo(() => props.source.transcriptJobs());
  const saves = createMemo(() => {
    const items = [...new Set([...props.live.open(), ...props.downloads.items()])];
    return items.length ? props.organize.items(items) : [];
  });
  const chats = createMemo(() => {
    const items = props.downloads.chatItems();
    return items.length ? props.organize.items(items) : [];
  });
  onSettled(() => {
    const timer = setInterval(() => {
      void refresh(singing);
      void refresh(transcripts);
      void refresh(summaries);
    }, 1000);
    return () => clearInterval(timer);
  });
  async function cancel(job: SingingJob) {
    try {
      await props.source.cancelSinging(job.item);
      void refresh(singing);
    } catch {
      toast.error("분석을 취소하지 못했어요.");
    }
  }
  async function cancelSummary(job: SummaryJob) {
    try {
      await props.source.cancelSummary(job.item);
      void refresh(summaries);
    } catch {
      toast.error("요약 생성을 취소하지 못했어요.");
    }
  }
  async function retrySummary(job: SummaryJob) {
    try {
      await props.source.summarize(job.item, job.regenerate);
      void refresh(summaries);
    } catch {
      toast.error("요약 생성을 시작하지 못했어요.");
    }
  }
  async function cancelTranscript(job: TranscriptJob) {
    try {
      await props.source.cancelTranscript(job.item);
      void refresh(transcripts);
    } catch {
      toast.error("스크립트 생성을 취소하지 못했어요.");
    }
  }
  async function retry(job: TranscriptJob) {
    await transcribe(props.source, job.item);
    void refresh(transcripts);
  }
  return (
    <Panel>
      <Page>
        <PageTitle>다운로드</PageTitle>
        <Errored fallback={<Alert tone="danger" title="작업을 읽지 못했어요." />}>
          <Loading fallback={<JobsSkeleton />}>
            <Show
              when={
                hasSinging() ||
                transcripts().length ||
                summaries().length ||
                saves().length ||
                chats().length
              }
              fallback={
                <Empty icon="download" title="진행 중인 작업이 없어요">
                  영상 저장과 분석 작업이 여기에 표시돼요.
                </Empty>
              }
            >
              <Show when={saves().length}>
                <section class={styles.content}>
                  <SectionHead>영상 저장</SectionHead>
                  <For each={saves()}>
                    {(item) => (
                      <Show when={itemStep(props.downloads, props.live, item.id)}>
                        {(step) => (
                          <div class={styles.job}>
                            <div class={styles.info}>
                              <strong>{item.title}</strong>
                              <Show
                                when={step().status === "downloading"}
                                fallback={
                                  <StatusChip status={step().status} label={step().label} />
                                }
                              >
                                <Progress label={step().label} value={step().value} labelled />
                              </Show>
                            </div>
                            <Show when={step().cancel}>
                              {(cancel) => (
                                <Button
                                  disabled={cancel().disabled}
                                  onClick={() => props.downloads.cancel(item.id)}
                                >
                                  {cancel().label}
                                </Button>
                              )}
                            </Show>
                          </div>
                        )}
                      </Show>
                    )}
                  </For>
                </section>
              </Show>
              <Show when={chats().length}>
                <section class={styles.content}>
                  <SectionHead>채팅 저장</SectionHead>
                  <For each={chats()}>
                    {(item) => (
                      <Show when={props.downloads.chat(item.id)}>
                        {(status) => (
                          <div class={styles.job}>
                            <div class={styles.info}>
                              <strong>{item.title}</strong>
                              <Show when={chatProgress(status())} fallback={describe(status())}>
                                {(reading) => <Progress {...reading()} />}
                              </Show>
                            </div>
                            <Show when={status().state !== "failed"}>
                              <Button
                                disabled={status().state === "publishing"}
                                onClick={() => props.downloads.cancelChat(item.id)}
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
              <Show when={hasSinging()}>
                <section class={styles.content}>
                  <SectionHead>노래 구간 분석</SectionHead>
                  <Show when={singing().prefetch !== null}>
                    <Progress label="모델 다운로드 중" value={singing().prefetch} />
                  </Show>
                  <For each={singing().jobs} keyed={(job) => job.item}>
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
              <GenerationJobs
                title="스크립트 생성"
                jobs={transcripts()}
                cancel={cancelTranscript}
                retry={retry}
              />
              <GenerationJobs
                title="요약 생성"
                jobs={summaries()}
                cancel={cancelSummary}
                retry={retrySummary}
              />
            </Show>
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

/** Which kinds of work run is not known yet, so the section has no title. */
function JobsSkeleton() {
  return (
    <div class={[styles.content, skeleton.place]} role="status" aria-label="작업 불러오는 중">
      <SectionHead>
        <Bar width="72px" />
      </SectionHead>
      <Repeat count={3}>
        {() => (
          <div class={styles.job} aria-hidden="true">
            <div class={styles.info}>
              <strong>
                <Bar width="45%" />
              </strong>
              <Bar width="96px" />
            </div>
            <ButtonPlace size="sm">취소</ButtonPlace>
          </div>
        )}
      </Repeat>
    </div>
  );
}

function GenerationJobs<T extends TranscriptJob | SummaryJob>(props: {
  title: string;
  jobs: T[];
  cancel: (job: T) => Promise<void>;
  retry: (job: T) => Promise<void>;
}) {
  return (
    <Show when={props.jobs.length}>
      <section class={styles.content}>
        <SectionHead>{props.title}</SectionHead>
        <For each={props.jobs} keyed={(job) => job.item}>
          {(job) => (
            <div class={styles.job}>
              <div class={styles.info}>
                <strong>{job().title}</strong>
                {generationProgress(job())}
              </div>
              <Switch
                fallback={
                  <Button size="sm" variant="outline" onClick={() => props.cancel(job())}>
                    취소
                  </Button>
                }
              >
                <Match when={job().stage.state === "done"}>
                  <Button
                    size="sm"
                    onClick={() =>
                      (location.hash = `play/${job().item}${"regenerate" in job() ? "/overview" : "/transcript/generated"}`)
                    }
                  >
                    결과 보기
                  </Button>
                </Match>
                <Match when={["failed", "cancelled"].includes(job().stage.state)}>
                  <Button size="sm" onClick={() => props.retry(job())}>
                    다시 시도
                  </Button>
                </Match>
              </Switch>
            </div>
          )}
        </For>
      </section>
    </Show>
  );
}
