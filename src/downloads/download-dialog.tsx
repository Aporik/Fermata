import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  refresh,
  Show,
} from "solid-js";
import type {
  BatchDto,
  ChannelId,
  ChannelPlanDto,
  ConditionDto,
  RuleInputDto,
} from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { ErrorText } from "../ui/components/error-text";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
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
  const plans = createMemo(() => props.source.list());
  const plan = () => plans().find((plan) => plan.id === props.channel);
  const [editing, setEditing] = createSignal<Editing | undefined>(() =>
    props.preset ? { condition: props.preset } : undefined,
  );
  const [problem, setProblem] = createSignal<string>();
  createEffect(
    () => props.revision,
    () => {
      void refresh(plans);
    },
  );

  async function change(run: () => Promise<ChannelPlanDto>) {
    setProblem(undefined);
    try {
      await run();
      void refresh(plans);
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
    return open.rule ? "편집" : "추가";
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
            <Alert tone="danger" title="요청을 처리하지 못했어요">
              <ErrorText error={message()} />
            </Alert>
          </div>
        )}
      </Show>
      <Errored
        fallback={(error, retry) => (
          <Alert
            tone="danger"
            title="불러오지 못했어요"
            action={<Button onClick={retry}>다시 시도</Button>}
          >
            <ErrorText error={error()} />
          </Alert>
        )}
      >
        <Loading fallback={<p class={styles.meta}>불러오는 중</p>}>
          <Show when={plan()}>
            {(current) => (
              <Show
                when={editing()}
                keyed
                fallback={
                  <div class={styles.list}>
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
                      <Show
                        when={current().rules.length}
                        fallback={<p class={styles.meta}>없음</p>}
                      >
                        <ol class={styles.rows}>
                          <For each={current().rules} keyed={(rule) => rule.id}>
                            {(rule, index) => (
                              <li class={styles.row}>
                                <span class={styles.order}>{index() + 1}</span>
                                <span class={styles.summary}>
                                  {describeCondition(rule().condition)}
                                </span>
                                <span
                                  class={styles.action}
                                  data-skip={rule().action.kind === "skip" ? "" : undefined}
                                >
                                  {actionLabel(rule().action, rule().condition)}
                                </span>
                                <Menu
                                  align="end"
                                  trigger={(button) => (
                                    <IconButton {...button} icon="moreVertical" label="규칙 메뉴" />
                                  )}
                                >
                                  <MenuItem
                                    icon="edit"
                                    onSelect={() =>
                                      setEditing({
                                        rule: { index: index(), rule: rule() },
                                        condition: rule().condition,
                                      })
                                    }
                                  >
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
                            )}
                          </For>
                        </ol>
                      </Show>
                    </section>
                    <Show when={current().batches.length}>
                      <section aria-label="한 번">
                        <h3 class={styles.label}>한 번</h3>
                        <ul class={styles.rows}>
                          <For each={current().batches} keyed={(batch) => batch.id}>
                            {(batch) => (
                              <BatchRow
                                batch={batch()}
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
                        추가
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
                      void refresh(plans);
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

function BatchRow(props: { batch: BatchDto; onStop: () => void; onRemove: () => void }) {
  const finished = () => props.batch.open === 0;
  const status = () => {
    const { done, failed, total } = props.batch;
    const parts = [`${done}/${total}`];
    if (failed) parts.push(`${failed}개 못 함`);
    return parts.join(" · ");
  };
  return (
    <li class={styles.row}>
      <div class={styles.batch}>
        <span class={styles.summary}>
          {describeCondition(props.batch.condition)}
          <Show when={!takesOnlyPosts(props.batch.condition)}>
            {" · "}
            {qualityLabel(props.batch.quality)}
          </Show>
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
