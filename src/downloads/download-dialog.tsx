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
  KindDto,
  RuleInputDto,
} from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { Field } from "../ui/components/field";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { Progress } from "../ui/components/progress";
import { Segmented } from "../ui/components/segmented";
import { Select } from "../ui/components/select";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import {
  actionChoice,
  actionLabel,
  actionOf,
  actions,
  describeCondition,
  kinds,
  qualities,
  qualityLabel,
  qualityOf,
  type ActionChoice,
  type PlansSource,
  type QualityChoice,
} from "./plans";
import styles from "./download-dialog.module.css";

type Mode = "rule" | "batch";
/** A new rule or batch (`index` is `null`), or the rule at `index`. */
type Editing = { index: number | null };

/** One channel's automatic rules and one-time batches, with the condition editor as a second view. */
export function DownloadDialog(props: {
  channel: ChannelId;
  source: PlansSource;
  automation: boolean;
  onAutomation: () => void;
  /** Changes whenever a save ends, so batch progress follows. */
  revision: number;
  onClose: () => void;
}) {
  const plans = createMemo(() => props.source.list());
  const plan = () => plans().find((plan) => plan.id === props.channel);
  const [editing, setEditing] = createSignal<Editing>();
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
    return open.index === null ? "추가" : "편집";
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
              {message()}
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
            {String(error())}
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
                                    onSelect={() => setEditing({ index: index() })}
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
                      <Button icon="add" onClick={() => setEditing({ index: null })}>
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

/** The editor that automatic rules and one-time batches share, with the items it matches now. */
function ConditionEditor(props: {
  plan: ChannelPlanDto;
  editing: Editing;
  source: PlansSource;
  onBack: () => void;
  onSaved: () => void;
}) {
  const rule = props.editing.index === null ? undefined : props.plan.rules[props.editing.index];
  const initial: ConditionDto = rule?.condition ?? { sources: null, kinds: [], words: [] };
  const [mode, setMode] = createSignal<Mode>("rule");
  const [everySource, setEverySource] = createSignal(initial.sources === null);
  const [picked, setPicked] = createSignal<string[]>(
    (initial.sources ?? props.plan.sources).map((source) => source.id),
  );
  const [chosenKinds, setKinds] = createSignal<KindDto[]>(
    initial.kinds.length ? initial.kinds : kinds.map((kind) => kind.value),
  );
  const [words, setWords] = createSignal(initial.words.join(", "));
  const [action, setAction] = createSignal<ActionChoice>(rule ? actionChoice(rule.action) : "best");
  const [saving, setSaving] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();

  const condition = createMemo<ConditionDto>(() => ({
    sources: everySource()
      ? null
      : props.plan.sources.filter((source) => picked().includes(source.id)),
    kinds: chosenKinds().length === kinds.length ? [] : chosenKinds(),
    words: words()
      .split(",")
      .map((word) => word.trim())
      .filter(Boolean),
  }));
  const valid = () => chosenKinds().length > 0 && (everySource() || picked().length > 0);
  const preview = createMemo(() =>
    valid() ? props.source.preview(props.plan.id, condition()) : null,
  );
  const batch = () => mode() === "batch";
  const quality = (): QualityChoice => {
    const choice = action();
    return choice === "skip" ? "best" : choice;
  };

  function toggle<T>(list: T[], value: T, on: boolean) {
    const rest = list.filter((other) => other !== value);
    return on ? [...rest, value] : rest;
  }

  async function save() {
    setSaving(true);
    setProblem(undefined);
    try {
      if (batch()) {
        await props.source.startBatch(props.plan.id, condition(), qualityOf(quality()));
      } else {
        const list: RuleInputDto[] = props.plan.rules.map(({ id, condition, action }) => ({
          id,
          condition,
          action,
        }));
        const changed: RuleInputDto = {
          id: rule?.id ?? null,
          condition: condition(),
          action: actionOf(action()),
        };
        if (props.editing.index === null) list.push(changed);
        else list[props.editing.index] = changed;
        await props.source.setRules(props.plan.id, list);
      }
      props.onSaved();
    } catch (error) {
      setProblem(String(error));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div class={styles.editor}>
      <Show when={!rule}>
        <Segmented<Mode>
          label="다운로드 방식"
          value={mode()}
          options={[
            { value: "rule", label: "자동" },
            { value: "batch", label: "한 번" },
          ]}
          onChange={setMode}
        />
      </Show>
      <Show when={props.plan.sources.length > 1}>
        <div class={styles.group}>
          <Segmented
            label="YouTube 채널"
            value={everySource() ? "every" : "some"}
            options={[
              { value: "every", label: "연결된 모든 채널" },
              { value: "some", label: "고르기" },
            ]}
            onChange={(value) => setEverySource(value === "every")}
          />
          <Show when={!everySource()}>
            <For each={props.plan.sources}>
              {(source) => (
                <Switch
                  label={source.id}
                  checked={picked().includes(source.id)}
                  onChange={(on) => setPicked((list) => toggle(list, source.id, on))}
                />
              )}
            </For>
          </Show>
        </div>
      </Show>
      {/* R4 adds posts to these kinds and chosen playlists as a scope. */}
      <fieldset class={styles.group}>
        <legend>종류</legend>
        <div class={styles.kinds}>
          <For each={kinds}>
            {(kind) => (
              <Switch
                label={kind.label}
                checked={chosenKinds().includes(kind.value)}
                onChange={(on) => setKinds((list) => toggle(list, kind.value, on))}
              />
            )}
          </For>
        </div>
      </fieldset>
      <Field
        label="제목에 들어 있는 말"
        description="쉼표로 나눠요"
        value={words()}
        onValueChange={(value: string) => setWords(value)}
      />
      <Show
        when={batch()}
        fallback={
          <Select
            label="화질"
            value={action()}
            options={actions}
            onChange={(value) => setAction(value)}
          />
        }
      >
        <Select<QualityChoice>
          label="화질"
          value={quality()}
          options={qualities}
          onChange={(value) => setAction(value)}
        />
      </Show>
      <Show when={problem()}>
        {(message) => (
          <Alert tone="danger" title="저장하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <section class={styles.preview} aria-label="맞는 항목">
        <Errored fallback={(error) => <p class={styles.meta}>{String(error())}</p>}>
          <Loading fallback={<p class={styles.meta}>찾는 중</p>}>
            <Show when={preview()} fallback={<p class={styles.meta}>맞는 항목 없음</p>}>
              {(found) => (
                <>
                  <p class={styles.count}>
                    {batch() ? `${found().queueable}개 저장` : `지금 ${found().matched}개 맞음`}
                    <Show when={batch() && found().matched > found().queueable}>
                      <span class={styles.meta}>
                        {" "}
                        · 이미 저장 {found().matched - found().queueable}개
                      </span>
                    </Show>
                  </p>
                  <ul class={styles.matches}>
                    <For each={found().items} keyed={(item) => item.id}>
                      {(item) => (
                        <li>
                          <span class={styles.title}>{item().title}</span>
                          <Show when={item().hasMedia}>
                            <StatusChip status="saved" />
                          </Show>
                          <span class={styles.meta}>{formatPublished(item().published).label}</span>
                        </li>
                      )}
                    </For>
                  </ul>
                  <Show when={found().matched > found().items.length}>
                    <p class={styles.meta}>외 {found().matched - found().items.length}개</p>
                  </Show>
                </>
              )}
            </Show>
          </Loading>
        </Errored>
      </section>
      <div class={styles.footer}>
        <Button icon="chevronLeft" onClick={() => props.onBack()}>
          뒤로
        </Button>
        <Button variant="primary" disabled={!valid() || saving()} onClick={() => void save()}>
          {batch() ? "지금 저장" : rule ? "저장" : "추가"}
        </Button>
      </div>
    </div>
  );
}
