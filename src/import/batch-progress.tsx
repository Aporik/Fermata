import { For, Show, createMemo, createSignal } from "solid-js";
import type {
  EntryId,
  ImportChannel,
  ImportFailure,
  ImportStatus,
  PlanGroup,
} from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { SectionHead } from "../ui/components/heading";
import { Progress } from "../ui/components/progress";
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";

import { channelName } from "./plan";
import styles from "./import-screen.module.css";

const failures: Record<ImportFailure, string> = {
  unassignedEntries: "채널을 지정하지 않은 영상이 있어요.",
  missingTool: "ffmpeg 또는 ffprobe를 찾지 못했어요.",
  unreadable: "파일을 읽을 수 없어요.",
  unsupported: "오디오나 영상이 없는 파일이에요.",
  alreadyImporting: "이 파일을 이미 가져오고 있어요.",
  insideArchive: "아카이브 안에 있는 파일이에요.",
  invalidYoutubeId: "YouTube 영상 ID가 올바르지 않아요.",
  duplicate: "이 YouTube 영상이 이미 있어요.",
  alreadyImported: "이미 가져온 파일이에요.",
  copy: "파일을 복사하지 못했어요.",
  archive: "아카이브에 저장하지 못했어요.",
};

export function terminal(status: ImportStatus | undefined) {
  return status?.state === "done" || status?.state === "failed" || status?.state === "cancelled";
}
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
  groups: PlanGroup[];
  statuses: Partial<Record<EntryId, ImportStatus>>;
}

export function BatchProgress(props: {
  batch: Batch;
  done: boolean;
  channels: ImportChannel[];
  onCancel: (entry: EntryId | null) => void;
  onOpen: (item: string) => void;
}) {
  const entries = createMemo(() => props.batch.groups.flatMap((g) => g.entries));
  const status = (id: number) => props.batch.statuses[id];
  const active = createMemo(() => {
    for (const entry of entries()) {
      const s = status(entry.id);
      if (s && s.state !== "queued" && !terminal(s)) return { entry, status: s };
    }
  });
  const outcomes = createMemo(() => {
    let ready = 0,
      attach = 0,
      cancelled = 0,
      failed = 0;
    for (const entry of entries()) {
      switch (status(entry.id)?.state) {
        case "done":
          if (entry.verdict.kind === "attach") attach++;
          else ready++;
          break;
        case "cancelled":
          cancelled++;
          break;
        case "failed":
          failed++;
          break;
      }
    }
    return { ready, attach, cancelled, failed, finished: ready + attach + cancelled + failed };
  });
  return (
    <div class={styles.stack}>
      <div class={styles.bar}>
        <strong>
          {props.done ? "가져오기 결과" : "가져오는 중"} · {outcomes().finished} /{" "}
          {entries().length}
        </strong>
        <StatusChip pill status="ready" count={outcomes().ready} />
        <StatusChip pill status="attach" count={outcomes().attach} />
        <StatusChip pill status="cancelled" count={outcomes().cancelled} />
        <StatusChip pill status="failed" count={outcomes().failed} />
        <span class={styles.spacer} />
        <Show when={!props.done}>
          <Button icon="close" variant="outline" onClick={() => props.onCancel(null)}>
            모두 취소
          </Button>
        </Show>
      </div>
      <Show when={active()}>
        {(current) => (
          <section class={styles.card}>
            <div class={styles.flex}>
              <strong class={styles.title}>{current().entry.title}</strong>
              <Button
                variant="ghost"
                size="sm"
                icon="close"
                disabled={current().status.state === "publishing"}
                onClick={() => props.onCancel(current().entry.id)}
              >
                이 영상 취소
              </Button>
            </div>
            <Progress
              label={progress(current().status).label}
              value={progress(current().status).value}
            />
          </section>
        )}
      </Show>
      <SectionHead count={props.batch.groups.length}>
        {props.done ? "채널별 결과" : "채널별 진행 상황"}
      </SectionHead>
      <For each={props.batch.groups}>
        {(group) => {
          const [expanded, setExpanded] = createSignal(false);
          const count = () => group.entries.filter((e) => terminal(status(e.id))).length;
          const failuresInGroup = createMemo(() =>
            group.entries.filter((e) => status(e.id)?.state === "failed"),
          );
          const listed = () => group.entries.length - failuresInGroup().length;
          return (
            <section class={styles.card}>
              <div class={styles.flex}>
                <div class={styles.meter}>
                  <Progress
                    label={`${channelName(group.target, props.channels)} · ${count()} / ${group.entries.length}`}
                    value={(100 * count()) / group.entries.length}
                  />
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  icon={expanded() ? "chevronDown" : "chevronRight"}
                  aria-expanded={expanded() ? "true" : "false"}
                  disabled={!listed()}
                  onClick={() => setExpanded(!expanded())}
                >
                  영상 {listed()}개 {expanded() ? "접기" : "보기"}
                </Button>
              </div>
              <For each={failuresInGroup()}>
                {(entry) => {
                  const failure = () => {
                    const s = status(entry.id);
                    return s?.state === "failed" ? s : undefined;
                  };
                  return (
                    <Show when={failure()}>
                      {(error) => (
                        <details class={styles.failure}>
                          <summary>
                            <StatusChip pill status="failed" /> {entry.title} ·{" "}
                            {failures[error().reason]}
                          </summary>
                          <p>{error().detail}</p>
                        </details>
                      )}
                    </Show>
                  );
                }}
              </For>
              <Show when={expanded()}>
                <ul>
                  <For each={group.entries}>
                    {(entry) => {
                      const item = () => {
                        const s = status(entry.id);
                        return s?.state === "done" ? s.item : undefined;
                      };
                      return (
                        <Show when={status(entry.id)?.state !== "failed"}>
                          <li class={styles.line}>
                            <span class={styles.title}>{entry.title}</span>
                            <Show when={item()}>
                              {(id) => (
                                <Button
                                  size="sm"
                                  icon="play"
                                  variant="ghost"
                                  onClick={() => props.onOpen(id())}
                                >
                                  열기
                                </Button>
                              )}
                            </Show>
                            <Show when={status(entry.id)?.state === "cancelled"}>
                              <StatusChip pill status="cancelled" />
                            </Show>
                            <Show when={!terminal(status(entry.id))}>
                              <Show
                                when={status(entry.id) && status(entry.id)?.state !== "queued"}
                                fallback={<StatusChip pill status="queued" />}
                              >
                                <StatusChip pill status="importing" />
                              </Show>
                              <Button
                                icon="close"
                                size="sm"
                                variant="ghost"
                                disabled={status(entry.id)?.state === "publishing"}
                                onClick={() => props.onCancel(entry.id)}
                              >
                                취소
                              </Button>
                            </Show>
                          </li>
                        </Show>
                      );
                    }}
                  </For>
                </ul>
              </Show>
            </section>
          );
        }}
      </For>
    </div>
  );
}
