import { createMemo, createSignal, Errored, For, Loading, Show } from "solid-js";
import type {
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  RuleInputDto,
  SourceId,
} from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { CancelButton, Dialog } from "../ui/components/dialog";
import { Field } from "../ui/components/field";
import { Segmented } from "../ui/components/segmented";
import { Select } from "../ui/components/select";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import {
  actionChoice,
  actionOf,
  actions,
  kinds,
  qualities,
  qualityOf,
  type ActionChoice,
  type PlansSource,
  type QualityChoice,
} from "./plans";
import styles from "./downloads-screen.module.css";

/** A rule to add (`index` is `null`) or to change, or a new batch. */
export type Editing = { kind: "rule"; index: number | null } | { kind: "batch" };

/** The condition editor that rules and batches share, with the items it matches now. */
export function ConditionDialog(props: {
  plan: ChannelPlanDto;
  editing: Editing;
  source: PlansSource;
  onClose: () => void;
  onSaved: (plan: ChannelPlanDto) => void;
}) {
  const rule = () => {
    const editing = props.editing;
    return editing.kind === "rule" && editing.index !== null
      ? props.plan.rules[editing.index]
      : undefined;
  };
  const initial = (): ConditionDto => rule()?.condition ?? { sources: null, kinds: [], words: [] };
  // Each draft starts from the rule being edited and keeps what the person changes.
  const [everySource, setEverySource] = createSignal(() => initial().sources === null);
  const [picked, setPicked] = createSignal<string[]>(() =>
    (initial().sources ?? props.plan.sources).map((source) => source.id),
  );
  const [chosenKinds, setKinds] = createSignal<KindDto[]>(() =>
    initial().kinds.length ? initial().kinds : kinds.map((kind) => kind.value),
  );
  const [words, setWords] = createSignal(() => initial().words.join(", "));
  const [action, setAction] = createSignal<ActionChoice>(() => {
    const editing = rule();
    return editing ? actionChoice(editing.action) : "best";
  });
  const [saving, setSaving] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();

  const condition = createMemo<ConditionDto>(() => ({
    sources: everySource()
      ? null
      : props.plan.sources.filter((source: SourceId) => picked().includes(source.id)),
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
  const batch = () => props.editing.kind === "batch";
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
      const editing = props.editing;
      if (editing.kind === "batch") {
        const choice = action();
        if (choice === "skip") return;
        props.onSaved(await props.source.startBatch(props.plan.id, condition(), qualityOf(choice)));
        return;
      }
      const rules: RuleInputDto[] = props.plan.rules.map(({ id, condition, action }) => ({
        id,
        condition,
        action,
      }));
      const changed: RuleInputDto = {
        id: rule()?.id ?? null,
        condition: condition(),
        action: actionOf(action()),
      };
      if (editing.index === null) rules.push(changed);
      else rules[editing.index] = changed;
      props.onSaved(await props.source.setRules(props.plan.id, rules));
    } catch (error) {
      setProblem(String(error));
    } finally {
      setSaving(false);
    }
  }

  const title = () => {
    if (batch()) return "일괄 저장";
    return rule() ? "규칙 편집" : "규칙 추가";
  };

  return (
    <Dialog
      open
      wide
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={title()}
      description={
        batch()
          ? "지금 있는 항목 중 조건에 맞고 아직 저장하지 않은 항목을 한 번 저장해요."
          : "자동 갱신이 새 항목을 찾으면 위에 있는 규칙부터 확인해, 처음 맞는 규칙 하나만 따라요."
      }
      actions={
        <>
          <CancelButton />
          <Button
            variant="primary"
            disabled={!valid() || saving() || (batch() && action() === "skip")}
            onClick={() => void save()}
          >
            {batch() ? "저장 시작" : "저장"}
          </Button>
        </>
      }
    >
      <div class={styles.editor}>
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
        <fieldset class={styles.group}>
          <legend>종류</legend>
          <For each={kinds}>
            {(kind) => (
              <Switch
                label={kind.label}
                checked={chosenKinds().includes(kind.value)}
                onChange={(on) => setKinds((list) => toggle(list, kind.value, on))}
              />
            )}
          </For>
        </fieldset>
        <Field
          label="제목에 들어 있는 말"
          description="쉼표로 나눠 적어요. 하나라도 들어 있으면 맞아요. 비워 두면 모든 제목이 맞아요."
          value={words()}
          onValueChange={(value: string) => setWords(value)}
        />
        <Show
          when={batch()}
          fallback={
            <Select
              label="맞으면"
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
      </div>
      <Show when={problem()}>
        {(message) => (
          <div class={styles.notice}>
            <Alert tone="danger" title="저장하지 못했어요">
              {message()}
            </Alert>
          </div>
        )}
      </Show>
      <section class={styles.preview} aria-label="조건에 맞는 항목">
        <Errored fallback={(error) => <p class={styles.meta}>{String(error())}</p>}>
          <Loading fallback={<p class={styles.meta}>맞는 항목을 찾는 중</p>}>
            <Show
              when={preview()}
              fallback={<p class={styles.meta}>종류와 채널을 하나 이상 골라요.</p>}
            >
              {(found) => (
                <>
                  <p class={styles.count}>
                    {batch()
                      ? `${found().queueable}개를 저장해요`
                      : `지금 있는 항목 중 ${found().matched}개가 맞아요`}
                    <Show when={batch() && found().matched > found().queueable}>
                      <span class={styles.meta}>
                        {" "}
                        · 이미 저장했거나 대기열에 넣은 {found().matched - found().queueable}개는
                        빼요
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
    </Dialog>
  );
}
