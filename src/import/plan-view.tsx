import { For, Show, createMemo, createSignal } from "solid-js";
import type { ImportPlan, Target } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { Progress } from "../ui/components/progress";
import { ChannelPicker, RenameChannel } from "./channel-picker";
import { StatusChip } from "../ui/components/status";
import { EntryTable } from "./entry-table";
import { features, fileName, hasFeature, skipReason } from "./format";
import { channelName, review, targetKey, type PlanActions, type ReviewGroup } from "./plan";
import styles from "./import-screen.module.css";

export function PlanView(props: {
  plan: ImportPlan;
  actions: PlanActions;
  scanning: boolean;
  onStart: () => void;
}) {
  const summary = createMemo(() => review(props.plan));
  const skippedCount = () =>
    summary().skipped.length + summary().excluded.length + props.plan.orphans.length;
  const count = () =>
    summary().total +
    summary().unassigned.length +
    summary().skipped.length +
    summary().excluded.length;
  const [expanded, setExpanded] = createSignal(false);
  return (
    <div class={styles.stack}>
      <Show
        when={props.scanning}
        fallback={
          <div class={styles.bar}>
            <strong>가져올 영상 {summary().total}개</strong>
            <StatusChip pill status="ready" count={summary().ready} />
            <StatusChip pill status="attach" count={summary().attach} />
            <span class={styles.spacer} />
            <Button
              variant="primary"
              icon="download"
              disabled={props.actions.busy || !summary().total || summary().unassigned.length > 0}
              onClick={() => props.onStart()}
            >
              가져오기 시작
            </Button>
          </div>
        }
      >
        <div class={styles.card}>
          <Progress
            value={null}
            label={`파일 확인 중 · 영상 후보 ${count()}개 · 짝이 없는 파일 ${props.plan.orphans.length}개`}
          />
        </div>
      </Show>
      <Show when={summary().unassigned.length > 0}>
        <section class={styles.card}>
          <Show
            when={!props.scanning}
            fallback={<StatusChip pill status="unassigned" count={summary().unassigned.length} />}
          >
            <EntryTable
              entries={summary().unassigned}
              mode={{ kind: "group", target: { kind: "unassigned" } }}
              actions={props.actions}
            />
          </Show>
        </section>
      </Show>
      <Show when={!props.scanning && !count() && !props.plan.orphans.length}>
        <Empty icon="film" title="가져올 파일이 없어요">
          다른 폴더나 파일을 선택해 주세요.
        </Empty>
      </Show>
      <Show when={summary().assigned.length > 0}>
        <SectionHead count={summary().assigned.length}>채널별 가져오기</SectionHead>
        <For each={summary().assigned} keyed={(group) => targetKey(group.target)}>
          {(group) => (
            <ChannelCard group={group()} actions={props.actions} scanning={props.scanning} />
          )}
        </For>
      </Show>
      <Show when={skippedCount() > 0}>
        <section class={styles.card}>
          <Button
            size="sm"
            variant="ghost"
            icon={expanded() ? "chevronDown" : "chevronRight"}
            aria-expanded={expanded() ? "true" : "false"}
            onClick={() => setExpanded(!expanded())}
          >
            건너뛰는 파일 {skippedCount()}개
          </Button>
          <Show when={expanded()}>
            <Show when={summary().excluded.length > 0}>
              <EntryTable
                entries={summary().excluded}
                mode={{ kind: "excluded" }}
                actions={props.actions}
              />
            </Show>
            <ul>
              <For each={summary().skipped} keyed={(entry) => entry.id}>
                {(entry) => (
                  <li class={styles.line} title={entry().media}>
                    <Icon name="film" />
                    <span class={styles.title}>{fileName(entry().media)}</span>
                    {skipReason(entry())}
                  </li>
                )}
              </For>
              <For each={props.plan.orphans} keyed={(s) => s.path}>
                {(s) => (
                  <li class={styles.line} title={s().path}>
                    <Icon name="fileText" />
                    <span class={styles.title}>{fileName(s().path)}</span>짝이 없는 파일
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </section>
      </Show>
    </div>
  );
}

function ChannelCard(props: { group: ReviewGroup; actions: PlanActions; scanning: boolean }) {
  const [expanded, setExpanded] = createSignal(false);
  const [anchor, setAnchor] = createSignal<HTMLElement>();
  const proposed = () => {
    const target = props.group.target;
    return target.kind === "new" ? target : undefined;
  };
  const ready = () => props.group.included.filter((e) => e.verdict.kind === "ready").length;
  function retarget(target: Target) {
    setAnchor(undefined);
    props.actions.move(props.group.movableIds, target);
  }
  return (
    <section class={styles.card}>
      <div class={styles.flex}>
        <span class={styles.channelIcon}>
          <Icon name={proposed()?.source ? "youtube" : "people"} size={20} />
        </span>
        <h3 class={styles.name}>{channelName(props.group.target, props.actions.channels)}</h3>
        <span class={styles.badge}>{proposed() ? "새 채널" : "기존 채널"}</span>
        <StatusChip pill status="ready" count={ready()} />
        <StatusChip pill status="attach" count={props.group.included.length - ready()} />
        <span class={styles.spacer} />
        <Show when={!props.scanning}>
          <Show when={proposed()}>
            {(target) => (
              <RenameChannel target={target()} disabled={props.actions.busy} onRename={retarget} />
            )}
          </Show>
          <Button
            size="sm"
            variant="outline"
            icon="swap"
            trailingIcon="chevronDown"
            disabled={props.actions.busy || !ready()}
            onClick={(event) => setAnchor(event.currentTarget)}
          >
            {proposed() ? "채널 합치기" : "채널 변경"}
          </Button>
          <Show when={anchor()}>
            {(el) => (
              <ChannelPicker
                anchor={el()}
                actions={props.actions}
                from={props.group.target}
                onMove={retarget}
                onClose={() => {
                  el().focus();
                  setAnchor(undefined);
                }}
              />
            )}
          </Show>
        </Show>
      </div>
      <div class={styles.coverage}>
        <For each={features}>
          {(feature) => (
            <span>
              <Icon name={feature.icon} size={15} />
              {feature.label}{" "}
              {props.group.included.filter((e) => hasFeature(e, feature.kind)).length}
            </span>
          )}
        </For>
        <span class={styles.spacer} />
        <Show when={!props.scanning}>
          <Button
            size="sm"
            variant="ghost"
            icon={expanded() ? "chevronDown" : "chevronRight"}
            aria-expanded={expanded() ? "true" : "false"}
            onClick={() => setExpanded(!expanded())}
          >
            영상 {props.group.included.length}개 {expanded() ? "접기" : "보기"}
          </Button>
        </Show>
      </div>
      <Show when={expanded() && !props.scanning}>
        <EntryTable
          entries={props.group.included}
          mode={{ kind: "group", target: props.group.target }}
          actions={props.actions}
        />
      </Show>
    </section>
  );
}
