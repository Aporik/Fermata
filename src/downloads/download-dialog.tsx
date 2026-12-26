import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  refresh,
  Repeat,
  Show,
} from "solid-js";
import type {
  BatchDto,
  ChannelId,
  ChannelPlanDto,
  ConditionDto,
  LinkedSourceDto,
  RuleInputDto,
} from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button, ButtonPlace, IconButton } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { Failed } from "../ui/components/failed";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { ConditionEditor, type Editing } from "./condition-editor";
import {
  actionLabel,
  describeCondition,
  qualityLabel,
  takesOnlyPosts,
  type PlansSource,
} from "./plans";
import styles from "./download-dialog.module.css";

/** One channel's automatic rules and one-time batches, with the condition editor as a second view. */
export function DownloadDialog(props: {
  channel: ChannelId;
  source: PlansSource;
  automation: boolean;
  onAutomation: () => void;
  /** Changes whenever a save ends, so batch progress follows. */
  revision: number;
  /** Opens the editor for a new rule or batch that starts from this condition. */
  preset?: ConditionDto;
  onClose: () => void;
}) {
  const plan = createMemo(() => props.source.plan(props.channel));
  const [editing, setEditing] = createSignal<Editing | undefined>(() =>
    props.preset ? { condition: props.preset } : undefined,
  );
  const [problem, setProblem] = createSignal<string>();
  // The first run only reads the revision the memo already loaded with.
  let loaded = false;
  createEffect(
    () => props.revision,
    () => {
      if (loaded) void refresh(plan);
      loaded = true;
    },
  );

  async function change(run: () => Promise<ChannelPlanDto>) {
    setProblem(undefined);
    try {
      await run();
      void refresh(plan);
    } catch (error) {
      setProblem(String(error));
    }
  }

  function rules(plan: ChannelPlanDto): RuleInputDto[] {
    return plan.rules.map(({ id, condition, action }) => ({ id, condition, action }));
  }

  function move(plan: ChannelPlanDto, index: number, by: -1 | 1) {
    const list = rules(plan);
    const [rule] = list.splice(index, 1);
    list.splice(index + by, 0, rule);
    void change(() => props.source.setRules(plan.id, list));
  }

  function remove(plan: ChannelPlanDto, index: number) {
    const list = rules(plan);
    list.splice(index, 1);
    void change(() => props.source.setRules(plan.id, list));
  }

  const title = () => {
    const open = editing();
    if (!open) return "다운로드";
    return open.rule ? "조건 편집" : "조건 추가";
  };

  return (
    <Dialog
      open
      wide
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={title()}
    >
      <Show when={problem()}>
        {(message) => (
          <div class={styles.notice}>
            <Failed title="요청을 처리하지 못했어요" error={message()} />
          </div>
        )}
      </Show>
      <Errored
        fallback={(error, retry) => (
          <Failed title="불러오지 못했어요" error={error()} onRetry={retry} />
        )}
      >
        <Loading fallback={editing() ? <EditorSkeleton /> : <RulesSkeleton />}>
          <Show when={plan()}>
            {(current) => (
              <Show
                when={editing()}
                keyed
                fallback={
                  <div class={styles.list}>
                    <Show when={current().rules.length}>
                      <section aria-label="자동">
                        <h3 class={styles.label}>자동</h3>
                        <Show when={!props.automation}>
                          <div class={styles.notice}>
                            <Alert
                              tone="info"
                              title="자동 갱신이 꺼져 있어요"
                              action={
                                <Button onClick={() => props.onAutomation()}>자동 갱신 켜기</Button>
                              }
                            />
                          </div>
                        </Show>
                        <ol class={styles.rows}>
                          <For each={current().rules} keyed={(rule) => rule.id}>
                            {(rule, index) => {
                              const condition = () =>
                                describeCondition(rule().condition, current().sources);
                              const edit = () =>
                                setEditing({
                                  rule: { index: index(), rule: rule() },
                                  condition: rule().condition,
                                });
                              return (
                                <li class={styles.row} data-press="">
                                  <Show when={current().rules.length > 1}>
                                    <span class={styles.order}>{index() + 1}</span>
                                  </Show>
                                  <button
                                    type="button"
                                    class={[styles.summary, styles.edit]}
                                    aria-label={`${condition()} 편집`}
                                    title={condition()}
                                    onClick={edit}
                                  >
                                    <span class={styles.condition}>{condition()}</span>
                                  </button>
                                  <span
                                    class={styles.action}
                                    data-skip={rule().action.kind === "skip" ? "" : undefined}
                                  >
                                    {actionLabel(rule().action, rule().condition)}
                                  </span>
                                  <Menu
                                    align="end"
                                    trigger={(button) => (
                                      <IconButton
                                        {...button}
                                        icon="moreVertical"
                                        label="규칙 메뉴"
                                      />
                                    )}
                                  >
                                    <MenuItem icon="edit" onSelect={edit}>
                                      편집
                                    </MenuItem>
                                    <MenuItem
                                      icon="arrowUp"
                                      disabled={index() === 0}
                                      onSelect={() => move(current(), index(), -1)}
                                    >
                                      위로
                                    </MenuItem>
                                    <MenuItem
                                      icon="arrowDown"
                                      disabled={index() === current().rules.length - 1}
                                      onSelect={() => move(current(), index(), 1)}
                                    >
                                      아래로
                                    </MenuItem>
                                    <MenuSeparator />
                                    <MenuItem
                                      icon="trash"
                                      danger
                                      onSelect={() => remove(current(), index())}
                                    >
                                      삭제
                                    </MenuItem>
                                  </Menu>
                                </li>
                              );
                            }}
                          </For>
                        </ol>
                      </section>
                    </Show>
                    <Show when={current().batches.length}>
                      <section aria-label="한 번">
                        <h3 class={styles.label}>한 번</h3>
                        <ul class={styles.rows}>
                          <For each={current().batches} keyed={(batch) => batch.id}>
                            {(batch) => (
                              <BatchRow
                                batch={batch()}
                                linked={current().sources}
                                onStop={() => void change(() => props.source.stopBatch(batch().id))}
                                onRemove={() =>
                                  void change(() => props.source.removeBatch(batch().id))
                                }
                              />
                            )}
                          </For>
                        </ul>
                      </section>
                    </Show>
                    <div class={styles.footer}>
                      <Button
                        icon="add"
                        onClick={() =>
                          setEditing({ condition: { sources: null, kinds: [], words: [] } })
                        }
                      >
                        조건 추가
                      </Button>
                    </div>
                  </div>
                }
              >
                {(open) => (
                  <ConditionEditor
                    plan={current()}
                    editing={open}
                    source={props.source}
                    onBack={() => setEditing(undefined)}
                    onSaved={() => {
                      setEditing(undefined);
                      void refresh(plan);
                    }}
                  />
                )}
              </Show>
            )}
          </Show>
        </Loading>
      </Errored>
    </Dialog>
  );
}

function RulesSkeleton() {
  return (
    <div class={styles.list}>
      <section>
        <h3 class={styles.label}>
          <Bar width="24px" />
        </h3>
        <div
          class={[styles.rows, skeleton.place]}
          role="status"
          aria-label="다운로드 규칙 불러오는 중"
        >
          <Repeat count={3}>
            {() => (
              <div class={styles.row} aria-hidden="true">
                <span class={styles.order} />
                <span class={styles.summary}>
                  <Bar width="50%" />
                </span>
                <span class={styles.action}>
                  <Bar width="56px" />
                </span>
                <ButtonPlace icon="moreVertical" />
              </div>
            )}
          </Repeat>
        </div>
      </section>
      <div class={styles.footer}>
        <Button icon="add" disabled>
          조건 추가
        </Button>
      </div>
    </div>
  );
}

/** The fields of a `ConditionEditor`, which starts from the channel's plan. */
function EditorSkeleton() {
  return (
    <div
      class={[styles.editor, skeleton.place]}
      role="status"
      aria-label="다운로드 조건 불러오는 중"
    >
      <Bar width="240px" />
      <Repeat count={3}>
        {() => (
          <div class={styles.group} aria-hidden="true">
            <Bar width="72px" />
            <Bar width="100%" />
          </div>
        )}
      </Repeat>
    </div>
  );
}

function BatchRow(props: {
  batch: BatchDto;
  linked: LinkedSourceDto[];
  onStop: () => void;
  onRemove: () => void;
}) {
  const finished = () => props.batch.open === 0 && !props.batch.reading;
  const summary = () => {
    const { condition, quality } = props.batch;
    const parts = [describeCondition(condition, props.linked)];
    if (!takesOnlyPosts(condition)) parts.push(qualityLabel(quality));
    return parts.join(" · ");
  };
  const status = () => {
    const { done, failed, total, reading, unread } = props.batch;
    const parts = reading && !total ? [] : [`${done}/${total}`];
    if (reading) parts.unshift("재생목록 읽는 중");
    if (failed) parts.push(`${failed}개 못 함`);
    if (unread) parts.push(`재생목록 ${unread}개 못 읽음`);
    return parts.join(" · ");
  };
  return (
    <li class={styles.row}>
      <div class={styles.batch}>
        <span class={[styles.summary, styles.condition]} title={summary()}>
          {summary()}
        </span>
        <Show when={!finished()} fallback={<span class={styles.meta}>{status()}</span>}>
          <Progress
            label={status()}
            value={
              props.batch.total
                ? ((props.batch.done + props.batch.failed) / props.batch.total) * 100
                : null
            }
          />
        </Show>
      </div>
      <Show
        when={finished()}
        fallback={
          <Button size="sm" icon="close" onClick={() => props.onStop()}>
            중지
          </Button>
        }
      >
        <IconButton icon="trash" label="목록에서 지우기" onClick={() => props.onRemove()} />
      </Show>
    </li>
  );
}
