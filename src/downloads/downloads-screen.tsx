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
import type { BatchDto, ChannelPlanDto, RuleInputDto } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRowsSkeleton } from "../ui/layout/result-row";
import { ConditionDialog, type Editing } from "./condition-dialog";
import { actionLabel, describeCondition, qualityLabel, type PlansSource } from "./plans";
import styles from "./downloads-screen.module.css";

/** One entry per channel with its ordered rules for new items and its batches for old ones. */
export function DownloadsScreen(props: {
  source: PlansSource;
  automation: boolean;
  onAutomation: () => void;
  /** Changes whenever a save ends, so batch progress follows. */
  revision: number;
}) {
  const plans = createMemo(() => props.source.list());
  const [editing, setEditing] = createSignal<{ plan: ChannelPlanDto; editing: Editing }>();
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

  return (
    <Panel>
      <Page>
        <PageTitle>다운로드</PageTitle>
        <Show when={!props.automation}>
          <div class={styles.notice}>
            <Alert
              tone="info"
              title="자동 갱신이 꺼져 있어요"
              action={<Button onClick={() => props.onAutomation()}>자동 갱신 켜기</Button>}
            >
              규칙은 자동 갱신이 켜져 있을 때 새로 찾은 항목에만 적용돼요.
            </Alert>
          </div>
        </Show>
        <Show when={problem()}>
          {(message) => (
            <div class={styles.notice}>
              <Alert
                tone="danger"
                title="요청을 처리하지 못했어요"
                action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
              >
                {message()}
              </Alert>
            </div>
          )}
        </Show>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="다운로드 규칙을 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              {String(error())}
            </Alert>
          )}
        >
          <Loading fallback={<ResultRowsSkeleton label="다운로드 규칙 불러오는 중" />}>
            <Show
              when={plans().length}
              fallback={
                <Empty icon="download" title="YouTube 채널이 없어요">
                  YouTube 채널을 등록하면 채널마다 저장 규칙을 정할 수 있어요.
                </Empty>
              }
            >
              <For each={plans()} keyed={(plan) => plan.id}>
                {(plan) => (
                  <section class={styles.channel}>
                    <SectionHead
                      action={
                        <>
                          <Button
                            icon="add"
                            onClick={() =>
                              setEditing({ plan: plan(), editing: { kind: "rule", index: null } })
                            }
                          >
                            규칙 추가
                          </Button>
                          <Button
                            icon="download"
                            onClick={() => setEditing({ plan: plan(), editing: { kind: "batch" } })}
                          >
                            일괄 저장
                          </Button>
                        </>
                      }
                    >
                      <a class={styles.name} href={`#channel/${plan().id}`}>
                        {plan().name}
                      </a>
                    </SectionHead>
                    <h3 class={styles.label}>새 항목 규칙</h3>
                    <Show
                      when={plan().rules.length}
                      fallback={<p class={styles.meta}>규칙이 없어 새 항목을 저장하지 않아요.</p>}
                    >
                      <ol class={styles.rules}>
                        <For each={plan().rules} keyed={(rule) => rule.id}>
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
                                {actionLabel(rule().action)}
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
                                      plan: plan(),
                                      editing: { kind: "rule", index: index() },
                                    })
                                  }
                                >
                                  편집
                                </MenuItem>
                                <MenuItem
                                  icon="arrowUp"
                                  disabled={index() === 0}
                                  onSelect={() => move(plan(), index(), -1)}
                                >
                                  위로
                                </MenuItem>
                                <MenuItem
                                  icon="arrowDown"
                                  disabled={index() === plan().rules.length - 1}
                                  onSelect={() => move(plan(), index(), 1)}
                                >
                                  아래로
                                </MenuItem>
                                <MenuSeparator />
                                <MenuItem
                                  icon="trash"
                                  danger
                                  onSelect={() => remove(plan(), index())}
                                >
                                  삭제
                                </MenuItem>
                              </Menu>
                            </li>
                          )}
                        </For>
                      </ol>
                    </Show>
                    <Show when={plan().batches.length}>
                      <h3 class={styles.label}>일괄 저장</h3>
                      <ul class={styles.rules}>
                        <For each={plan().batches} keyed={(batch) => batch.id}>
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
                    </Show>
                  </section>
                )}
              </For>
            </Show>
          </Loading>
        </Errored>
      </Page>
      <Show when={editing()}>
        {(open) => (
          <ConditionDialog
            plan={open().plan}
            editing={open().editing}
            source={props.source}
            onClose={() => setEditing(undefined)}
            onSaved={() => {
              setEditing(undefined);
              void refresh(plans);
            }}
          />
        )}
      </Show>
    </Panel>
  );
}

function BatchRow(props: { batch: BatchDto; onStop: () => void; onRemove: () => void }) {
  const finished = () => props.batch.open === 0;
  const status = () => {
    const { done, failed, total } = props.batch;
    const parts = [`${total}개 중 ${done}개 저장`];
    if (failed) parts.push(`${failed}개 못 함`);
    return parts.join(" · ");
  };
  return (
    <li class={styles.row}>
      <div class={styles.batch}>
        <span class={styles.summary}>
          {describeCondition(props.batch.condition)} · {qualityLabel(props.batch.quality)}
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
