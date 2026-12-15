import {
  createMemo,
  createSignal,
  createStore,
  Errored,
  For,
  Loading,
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
import { review, scanPreview, type PlanActions } from "./plan";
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

function Importer(props: { source: ImportSource }) {
  const library = createMemo(() => props.source.library());
  const [plan, setPlan] = createSignal<ImportPlan>();
  const [scanning, setScanning] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [batch, setBatch] = createSignal<Batch>();
  const [done, setDone] = createSignal(false);
  const [state, setState] = createStore<{ statuses: Partial<Record<EntryId, ImportStatus>> }>({
    statuses: {},
  });
  const running = () => !!batch() && !done();
  const locked = () => busy() || running() || !!library().missingTool;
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
      setBatch(undefined);
      setDone(false);
      setScanning(true);
      setPlan({ groups: [], orphans: [] });
      const preview = scanPreview(setPlan);
      try {
        setPlan(await props.source.plan(paths, (found) => preview.found(found)));
      } catch (error) {
        setPlan(undefined);
        throw error;
      } finally {
        preview.close();
        setScanning(false);
      }
    });
  }

  function edit(request: (plan: ImportPlan) => Promise<ImportPlan>) {
    return change(async () => {
      const current = plan();
      if (current) setPlan(await request(current));
    });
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
    move: (ids, target) => edit((current) => props.source.move(current, ids, target)),
    exclude: (ids, excluded) => edit((current) => props.source.setExcluded(current, ids, excluded)),
  };

  function start() {
    const current = plan();
    if (!current) return;
    const { assigned, unassigned, total } = review(current);
    if (unassigned.length || !total) return;
    void change(async () => {
      setState((draft) => {
        draft.statuses = {};
      });
      const remaining = new Set(
        assigned.flatMap((group) => group.entries.map((entry) => entry.id)),
      );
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
            setDone(true);
            void refresh(library);
          }
        }
      });
      setBatch({ id, groups: assigned, statuses: state.statuses });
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
      <Show
        when={batch()}
        fallback={
          <Show
            when={plan()}
            fallback={
              <Show when={!library().missingTool}>
                <Empty icon="folder" title="가져올 파일을 골라 주세요">
                  파일이나 폴더를 선택하면 채널별로 나눠서 보여 드려요.
                </Empty>
              </Show>
            }
          >
            {(current) => (
              <PlanView plan={current()} scanning={scanning()} actions={actions} onStart={start} />
            )}
          </Show>
        }
      >
        {(current) => (
          <BatchProgress
            batch={current()}
            channels={library().channels}
            done={done()}
            onOpen={open}
            onCancel={(entry) => {
              void guarded(() => props.source.cancel(current().id, entry));
            }}
          />
        )}
      </Show>
      <Show when={!plan() || done()}>
        <Library library={library()} onOpen={open} onRefresh={() => refresh(library)} />
      </Show>
    </div>
  );
}

function Library(props: {
  library: ImportLibrary;
  onRefresh: () => Promise<unknown>;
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
            onClick={async () => {
              await props.onRefresh();
            }}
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
