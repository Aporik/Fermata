import {
  affects,
  isPending,
  createMemo,
  createSignal,
  createStore,
  Errored,
  For,
  Loading,
  Switch,
  Match,
  Show,
  refresh,
} from "solid-js";
import type { EntryId, ImportLibrary, ImportPlan, ImportStatus, Target } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { StatusChip } from "../ui/components/status";
import { Page, Panel } from "../ui/layout/panel";
import { BatchProgress, terminal, type Batch } from "./batch-progress";
import type { ImportSource } from "./import-source";
import { moveEntries, setExcluded, review, scanPreview, type PlanActions } from "./plan";
import { PlanView } from "./plan-view";
import styles from "./import-screen.module.css";

export function ImportScreen(props: { source: ImportSource }) {
  return (
    <div class={styles.screen}>
      <Panel>
        <Page>
          <Errored
            fallback={(error, retry) => (
              <Alert
                title="아카이브를 열지 못했어요"
                tone="danger"
                action={
                  <Button icon="refresh" onClick={retry}>
                    다시 시도
                  </Button>
                }
              >
                {String(error())}
              </Alert>
            )}
          >
            <Loading
              fallback={
                <div class={styles.skeleton} role="status" aria-label="아카이브 여는 중">
                  <span />
                  <span />
                  <span />
                </div>
              }
            >
              <Importer source={props.source} />
            </Loading>
          </Errored>
        </Page>
      </Panel>
    </div>
  );
}

type Stage =
  | { kind: "idle" }
  | { kind: "scanning"; plan: ImportPlan }
  | { kind: "review"; plan: ImportPlan }
  | { kind: "batch"; batch: Batch; done: boolean };

function Importer(props: { source: ImportSource }) {
  const library = createMemo(() => props.source.library());
  const [stage, setStage] = createSignal<Stage>({ kind: "idle" });
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const plan = () => {
    const current = stage();
    return current.kind === "review" || current.kind === "scanning" ? current.plan : undefined;
  };
  const batchStage = () => {
    const current = stage();
    return current.kind === "batch" ? current : undefined;
  };
  const locked = () => busy() || batchStage()?.done === false || !!library().missingTool;
  const targets = createMemo<Target[]>(() => [
    ...library().channels.map((channel): Target => ({ kind: "existing", channel: channel.id })),
    ...(plan()?.groups ?? []).map((g) => g.target).filter((t) => t.kind === "new"),
  ]);

  async function guarded(task: () => Promise<void>) {
    setProblem(undefined);
    try {
      await task();
      return true;
    } catch (error) {
      setProblem(String(error));
      return false;
    }
  }

  async function change(task: () => Promise<void>) {
    if (locked()) return false;
    setBusy(true);
    try {
      return await guarded(task);
    } finally {
      setBusy(false);
    }
  }

  function pick(folder: boolean) {
    void change(async () => {
      const paths = await props.source.pick(folder);
      if (!paths.length) return;
      const scanning = (plan: ImportPlan) => setStage({ kind: "scanning", plan });
      scanning({ groups: [], orphans: [] });
      const preview = scanPreview(scanning);
      try {
        const plan = await props.source.plan(paths, (found) => preview.found(found));
        setStage({ kind: "review", plan });
      } catch (error) {
        setStage({ kind: "idle" });
        throw error;
      } finally {
        preview.close();
      }
    });
  }

  function edit(update: (plan: ImportPlan) => ImportPlan) {
    const current = stage();
    if (locked() || current.kind !== "review") return false;
    setStage({ kind: "review", plan: update(current.plan) });
    return true;
  }
  const actions: PlanActions = {
    get busy() {
      return locked();
    },
    get channels() {
      return library().channels;
    },
    get targets() {
      return targets();
    },
    move: (ids, target) => edit((current) => moveEntries(current, ids, target)),
    exclude: (ids, excluded) => edit((current) => setExcluded(current, ids, excluded)),
  };

  function start() {
    const current = plan();
    if (!current) return;
    const { assigned, unassigned, total } = review(current);
    if (unassigned.length || !total) return;
    void change(async () => {
      const [state, setState] = createStore<{ statuses: Partial<Record<EntryId, ImportStatus>> }>({
        statuses: {},
      });
      const groups = assigned.map(({ target, included }) => ({ target, entries: included }));
      const remaining = new Set(groups.flatMap((group) => group.entries.map((entry) => entry.id)));
      const id = await props.source.start(current, ({ entry, status }) => {
        if (!remaining.has(entry)) return;
        setState((draft) => {
          const current = draft.statuses[entry];
          if (current?.state === "copying" && status.state === "copying") {
            current.positionMs = status.positionMs;
            current.durationMs = status.durationMs;
          } else {
            draft.statuses[entry] = status;
          }
        });
        if (terminal(status)) {
          remaining.delete(entry);
          if (!remaining.size) {
            setStage((previous) =>
              previous.kind === "batch" ? { ...previous, done: true } : previous,
            );
            void refresh(library);
          }
        }
      });
      setStage({
        kind: "batch",
        batch: { id, groups, statuses: state.statuses },
        done: remaining.size === 0,
      });
    });
  }
  const open = (item: string) => {
    void guarded(() => props.source.open(item));
  };
  return (
    <div class={styles.content}>
      <div>
        <PageTitle
          action={
            <div class={styles.actions}>
              <Button size="sm" icon="fileText" disabled={locked()} onClick={() => pick(false)}>
                파일 선택
              </Button>
              <Button size="sm" icon="folder" disabled={locked()} onClick={() => pick(true)}>
                폴더 선택
              </Button>
            </div>
          }
        >
          파일 가져오기
        </PageTitle>
        <p class={styles.archive} title={library().archive}>
          <Icon name="folder" size={15} />
          {library().archive}
        </p>
      </div>
      <Show when={library().missingTool}>
        {(detail) => (
          <Alert
            tone="danger"
            title={
              detail().includes("ffprobe") ? "ffprobe를 찾지 못했어요" : "ffmpeg를 찾지 못했어요"
            }
          >
            ffmpeg와 ffprobe를 PATH에 추가하고 Fermata를 다시 열어 주세요.
          </Alert>
        )}
      </Show>
      <Show when={problem()}>
        {(message) => (
          <Alert tone="danger" title="요청을 처리하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <Switch>
        <Match when={stage().kind === "idle"}>
          <Show when={!library().missingTool}>
            <Empty icon="folder" title="가져올 파일을 골라 주세요">
              파일이나 폴더를 선택하면 채널별로 나눠서 보여 드려요.
            </Empty>
          </Show>
        </Match>
        <Match when={plan()}>
          {(current) => (
            <PlanView
              plan={current()}
              scanning={stage().kind === "scanning"}
              actions={actions}
              onStart={start}
            />
          )}
        </Match>
        <Match when={batchStage()}>
          {(current) => (
            <BatchProgress
              batch={current().batch}
              channels={library().channels}
              done={current().done}
              onOpen={open}
              onCancel={(entry) => {
                void guarded(() => props.source.cancel(current().batch.id, entry));
              }}
            />
          )}
        </Match>
      </Switch>
      <Show when={stage().kind === "idle" || batchStage()?.done}>
        <Library
          library={library()}
          onOpen={open}
          refreshing={isPending(() => library())}
          onRefresh={() => {
            affects(library);
            void refresh(library);
          }}
        />
      </Show>
    </div>
  );
}

function Library(props: {
  library: ImportLibrary;
  refreshing: boolean;
  onRefresh: () => void;
  onOpen: (item: string) => void;
}) {
  return (
    <section class={styles.stack}>
      <SectionHead
        count={props.library.channels.length}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon="refresh"
            aria-busy={props.refreshing ? "true" : undefined}
            disabled={props.refreshing}
            onClick={() => props.onRefresh()}
          >
            새로고침
          </Button>
        }
      >
        아카이브
      </SectionHead>
      <For each={props.library.channels} keyed={(channel) => channel.id}>
        {(channel) => (
          <details class={styles.card} open={props.library.channels.length === 1}>
            <summary>
              {channel().name} · {channel().items.length}개
            </summary>
            <ul>
              <For each={channel().items} keyed={(item) => item.id}>
                {(item) => (
                  <li class={styles.line}>
                    <Icon name={item().media === "audio" ? "music" : "film"} />
                    <span class={styles.title}>{item().title}</span>
                    <Show when={item().missing}>
                      <StatusChip status="fileMissing" />
                    </Show>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon="play"
                      disabled={item().media === null || item().missing}
                      onClick={() => props.onOpen(item().id)}
                    >
                      열기
                    </Button>
                  </li>
                )}
              </For>
            </ul>
          </details>
        )}
      </For>
    </section>
  );
}
