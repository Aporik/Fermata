import {
  affects,
  isPending,
  createEffect,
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
import { ErrorText } from "../ui/components/error-text";
import { Kbd } from "../ui/components/kbd";
import { Popover } from "../ui/components/popover";
import { SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { StatusChip } from "../ui/components/status";
import { Panel } from "../ui/layout/panel";
import { BatchProgress, type Batch } from "./batch-progress";
import type { ImportSource } from "./import-source";
import {
  terminal,
  moveEntries,
  setExcluded,
  batchGroups,
  scanPreview,
  type PlanActions,
} from "./plan";
import { PlanView } from "./plan-view";
import styles from "./import-screen.module.css";

interface ImportProps {
  active?: boolean;
  source: ImportSource;
  onActiveChange?: (active: boolean) => void;
  onImported?: () => void;
}

export function ImportScreen(props: ImportProps) {
  return (
    <div class={styles.screen}>
      <Panel fixed>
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
              <ErrorText error={error()} />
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
            <Importer {...props} />
          </Loading>
        </Errored>
      </Panel>
    </div>
  );
}

type Stage =
  | { kind: "idle" }
  | { kind: "scanning"; plan: ImportPlan }
  | { kind: "review"; plan: ImportPlan }
  | { kind: "batch"; batch: Batch; done: boolean };

function Importer(props: ImportProps) {
  const library = createMemo(() => props.source.library());
  const [stage, setStage] = createSignal<Stage>({ kind: "idle" });
  const [busy, setBusy] = createSignal(false);
  const running = createMemo(() => {
    const current = stage();
    return (
      busy() ||
      current.kind === "scanning" ||
      current.kind === "review" ||
      (current.kind === "batch" && !current.done)
    );
  });
  createEffect(
    () => running(),
    (active) => {
      props.onActiveChange?.(active);
    },
  );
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

  function pick(folder: boolean, onPicked?: () => void, selected?: string[]) {
    void change(async () => {
      const previous = stage();
      const paths = selected ?? (await props.source.pick(folder));
      if (!paths.length) return;
      onPicked?.();
      const scanning = (plan: ImportPlan) => setStage({ kind: "scanning", plan });
      scanning({ groups: [], orphans: [] });
      const preview = scanPreview(scanning);
      try {
        const plan = await props.source.plan(paths, (found) => preview.found(found));
        setStage({ kind: "review", plan });
      } catch (error) {
        setStage(previous);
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
    const groups = batchGroups(current);
    if (!groups) return;
    void change(async () => {
      const [state, setState] = createStore<{ statuses: Partial<Record<EntryId, ImportStatus>> }>({
        statuses: {},
      });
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
            props.onImported?.();
          }
        }
      });
      setStage({
        kind: "batch",
        batch: { id, plan: current, groups, statuses: state.statuses },
        done: remaining.size === 0,
      });
    });
  }
  const open = (item: string) => {
    void guarded(() => props.source.open(item));
  };
  return (
    <div class={styles.content}>
      <Steps
        step={batchStage() ? (batchStage()?.done ? 4 : 3) : stage().kind === "review" ? 2 : 1}
      />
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
            <ErrorText error={message()} />
          </Alert>
        )}
      </Show>
      <Switch>
        <Match when={stage().kind === "idle"}>
          <section class={styles.idle}>
            <div class={styles.picker}>
              <Icon name="folder" size={48} />
              <h2>동영상과 오디오 가져오기</h2>
              <p>폴더를 선택하면 하위 폴더까지 찾아 채널별로 정리해요.</p>
              <div class={styles.actions}>
                <Button
                  size="lg"
                  variant="primary"
                  icon="folder"
                  disabled={locked()}
                  onClick={() => pick(true)}
                >
                  폴더 선택
                </Button>
                <Button
                  size="lg"
                  variant="outline"
                  icon="fileText"
                  disabled={locked()}
                  onClick={() => pick(false)}
                >
                  파일 선택
                </Button>
              </div>
            </div>
            <div class={styles.trust}>
              <Icon name="copy" />
              원본 파일 유지 <Icon name="music" />
              무손실 스트림 복사 <Icon name="captions" />
              자막·썸네일 자동 연결
            </div>
            <Library
              library={library()}
              onOpen={open}
              refreshing={isPending(() => library())}
              onRefresh={() => {
                affects(library);
                void refresh(library);
              }}
            />
          </section>
        </Match>
        <Match when={plan()}>
          {(current) => (
            <PlanView
              active={props.active}
              plan={current()}
              scanning={stage().kind === "scanning"}
              actions={actions}
              onStart={start}
              onPick={pick}
            />
          )}
        </Match>
        <Match when={batchStage()}>
          {(current) => (
            <Show
              when={current().done}
              fallback={
                <BatchProgress
                  batch={current().batch}
                  channels={library().channels}
                  onCancel={(entry) => {
                    void guarded(() => props.source.cancel(current().batch.id, entry));
                  }}
                />
              }
            >
              <PlanView
                active={props.active}
                plan={current().batch.plan}
                scanning={false}
                actions={actions}
                result={{
                  statuses: current().batch.statuses,
                  onOpen: open,
                  onReview: (paths) => pick(false, undefined, paths),
                  onFinish: () => {
                    setProblem(undefined);
                    setStage({ kind: "idle" });
                  },
                }}
              />
            </Show>
          )}
        </Match>
      </Switch>
    </div>
  );
}

function Steps(props: { step: number }) {
  return (
    <header class={styles.steps}>
      <h1>파일 가져오기</h1>
      <ol>
        <For each={["파일 선택", "항목 검토", "가져오기", "결과"]}>
          {(name, i) => (
            <li
              aria-current={props.step === i() + 1 ? "step" : undefined}
              data-past={i() + 1 < props.step ? "" : undefined}
            >
              <span>{i() + 1 < props.step ? <Icon name="check" size={14} /> : i() + 1}</span>
              {name}
            </li>
          )}
        </For>
      </ol>
      <Show when={props.step === 2 || props.step === 4}>
        <Popover
          title="단축키"
          align="end"
          trigger={(trigger) => (
            <Button {...trigger} size="sm" variant="ghost" icon="key">
              단축키
            </Button>
          )}
        >
          <div class={styles.shortcut}>
            검색<Kbd>/</Kbd>
          </div>
          <Show when={props.step === 2}>
            <For
              each={[
                ["범위 선택", "Shift + 클릭"],
                ["채널 변경", "M"],
                ["제외 / 복원", "X"],
                ["선택 해제", "Esc"],
              ]}
            >
              {(pair) => (
                <div class={styles.shortcut}>
                  {pair[0]}
                  <Kbd>{pair[1]}</Kbd>
                </div>
              )}
            </For>
          </Show>
        </Popover>
      </Show>
    </header>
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
        <span class={styles.archive}>
          <Icon name="folder" /> {props.library.archive}
        </span>
      </SectionHead>
      <Show when={props.library.channels.length}>
        <details class={styles.library}>
          <summary>
            <Icon name="chevronRight" size={14} />
            아카이브의 채널 {props.library.channels.length}개
          </summary>
          <For each={props.library.channels} keyed={(channel) => channel.id}>
            {(channel) => (
              <details class={styles.card} open={props.library.channels.length === 1}>
                <summary>
                  <Icon name="chevronRight" size={14} />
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
                        <Show when={item().media !== null && !item().missing}>
                          <Button
                            size="sm"
                            variant="ghost"
                            icon="play"
                            onClick={() => props.onOpen(item().id)}
                          >
                            열기
                          </Button>
                        </Show>
                      </li>
                    )}
                  </For>
                </ul>
              </details>
            )}
          </For>
        </details>
      </Show>
    </section>
  );
}
