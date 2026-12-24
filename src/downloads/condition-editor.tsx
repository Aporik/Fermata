import { createMemo, createSignal, Errored, For, Loading, onSettled, Repeat, Show } from "solid-js";
import type {
  ChannelId,
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  PreviewDto,
  RuleDto,
  RuleInputDto,
} from "../desktop/bindings";
import { latestOnly } from "../library/latest-only";
import { PublishedDate } from "../videos/published-date";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Failed } from "../ui/components/failed";
import { Field } from "../ui/components/field";
import { Icon } from "../ui/components/icon";
import { Segmented } from "../ui/components/segmented";
import { Select } from "../ui/components/select";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import {
  actionChoice,
  actionOf,
  actions,
  itemKinds,
  kinds,
  postActions,
  qualities,
  qualityOf,
  sourceLabel,
  type ActionChoice,
  type PlansSource,
  type QualityChoice,
} from "./plans";
import { createPlaylistChoices } from "./playlist-choices";
import { PlaylistPicker } from "./playlist-picker";
import styles from "./download-dialog.module.css";

type Mode = "rule" | "batch";
type Scope = "channel" | "playlists";
/** What the editor opens with, read once when it opens. */
export type Editing = {
  /** The edited rule and its place, absent for a new rule or batch. */
  rule?: { index: number; rule: RuleDto };
  condition: ConditionDto;
};

/** The preview waits this long after typing. */
const PAUSE_MS = 150;

function toggle<T>(list: T[], value: T, on: boolean) {
  const rest = list.filter((other) => other !== value);
  return on ? [...rest, value] : rest;
}

/** The editor that automatic rules and one-time batches share, with the items it matches now. */
export function ConditionEditor(props: {
  plan: ChannelPlanDto;
  editing: Editing;
  source: PlansSource;
  onBack: () => void;
  onSaved: () => void;
}) {
  // The editor opens for one rule and never follows a later change of `editing`.
  const rule = props.editing.rule?.rule;
  const initial = props.editing.condition;
  const [mode, setMode] = createSignal<Mode>("rule");
  const [scope, setScope] = createSignal<Scope>(
    initial.playlists?.length ? "playlists" : "channel",
  );
  const [everySource, setEverySource] = createSignal(initial.sources === null);
  // `null` picks every linked channel until the person changes the choice.
  const [picked, setPicked] = createSignal<string[] | null>(
    initial.sources?.map((source) => source.id) ?? null,
  );
  const linked = () => props.plan.sources.map(({ source }) => source);
  const pickedIds = () => picked() ?? linked().map((source) => source.id);
  const [chosenKinds, setKinds] = createSignal<KindDto[]>(
    initial.kinds.length ? initial.kinds : itemKinds,
  );
  const [playlists, setPlaylists] = createSignal<string[]>(initial.playlists ?? []);
  const [words, setWords] = createSignal(initial.words.join(", "));
  /** The words the preview looks for, which follow `words` once typing pauses. */
  const [settledWords, setSettledWords] = createSignal(initial.words.join(", "));
  let timer: number | undefined;
  onSettled(() => () => window.clearTimeout(timer));
  function type(value: string) {
    setWords(value);
    window.clearTimeout(timer);
    timer = window.setTimeout(() => setSettledWords(value), PAUSE_MS);
  }
  const [action, setAction] = createSignal<ActionChoice>(rule ? actionChoice(rule.action) : "best");
  const choices = createPlaylistChoices({
    source: () => props.source,
    linked,
  });
  const [saving, setSaving] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();

  const onlyPosts = () =>
    scope() === "channel" && chosenKinds().length === 1 && chosenKinds()[0] === "posts";
  function condition(text: string): ConditionDto {
    const list = text
      .split(",")
      .map((word) => word.trim())
      .filter(Boolean);
    if (scope() === "playlists")
      return { sources: null, kinds: [], words: list, playlists: playlists() };
    const chosen = kinds.map((kind) => kind.value).filter((kind) => chosenKinds().includes(kind));
    const everyItem = itemKinds.every((kind) => chosen.includes(kind));
    return {
      sources: everySource() ? null : linked().filter((source) => pickedIds().includes(source.id)),
      // Empty takes every item kind and never posts.
      kinds: everyItem && !chosen.includes("posts") ? [] : chosen,
      words: onlyPosts() ? [] : list,
    };
  }
  const valid = () =>
    scope() === "playlists"
      ? playlists().length > 0
      : chosenKinds().length > 0 && (everySource() || pickedIds().length > 0);
  const previewed = createMemo(() => condition(settledWords()), {
    equals: (a, b) => JSON.stringify(a) === JSON.stringify(b),
  });
  const find = latestOnly((asked: { channel: ChannelId; condition: ConditionDto }) =>
    props.source.preview(asked.channel, asked.condition),
  );
  // Reading the plan also asks again after each finished save, which changes what a batch takes.
  const preview = createMemo(() =>
    valid() ? find({ channel: props.plan.id, condition: previewed() }) : null,
  );
  const batch = () => mode() === "batch";
  const quality = (): QualityChoice => {
    const choice = action();
    return choice === "skip" ? "best" : choice;
  };

  async function save() {
    setSaving(true);
    setProblem(undefined);
    try {
      if (batch()) {
        await props.source.startBatches(props.plan.id, [
          { condition: condition(words()), quality: qualityOf(quality()), recent: null },
        ]);
      } else {
        const list: RuleInputDto[] = props.plan.rules.map(({ id, condition, action }) => ({
          id,
          condition,
          action,
        }));
        const changed: RuleInputDto = {
          id: rule?.id ?? null,
          condition: condition(words()),
          action: actionOf(action()),
        };
        const place = props.editing.rule;
        if (place) list[place.index] = changed;
        else list.push(changed);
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
      <div class={styles.modes}>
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
        <Segmented<Scope>
          label="대상"
          value={scope()}
          options={[
            { value: "channel", label: "채널" },
            { value: "playlists", label: "재생목록" },
          ]}
          onChange={setScope}
        />
      </div>
      <Show
        when={scope() === "playlists"}
        fallback={
          <>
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
                    {({ source }) => (
                      <Switch
                        label={sourceLabel(source.id, props.plan.sources)}
                        checked={pickedIds().includes(source.id)}
                        onChange={(on) => setPicked(toggle(pickedIds(), source.id, on))}
                      />
                    )}
                  </For>
                </Show>
              </div>
            </Show>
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
          </>
        }
      >
        <fieldset class={styles.group}>
          <legend>재생목록</legend>
          <PlaylistPicker
            choices={choices}
            chosen={playlists()}
            preview={preview()}
            onChange={setPlaylists}
          />
        </fieldset>
      </Show>
      <Field
        label="제목에 들어 있는 말"
        placeholder="쉼표로 나눠 입력"
        value={words()}
        disabled={onlyPosts()}
        onValueChange={type}
      />
      <Show
        when={batch()}
        fallback={
          <Select
            label={onlyPosts() ? "동작" : "화질"}
            value={onlyPosts() && action() !== "skip" ? "best" : action()}
            options={onlyPosts() ? postActions : actions}
            onChange={(value) => setAction(value)}
          />
        }
      >
        <Select<QualityChoice>
          label="화질"
          value={quality()}
          options={qualities}
          disabled={onlyPosts()}
          onChange={(value) => setAction(value)}
        />
      </Show>
      <Show when={problem()}>
        {(message) => (
          <Failed
            title={batch() ? "다운로드하지 못했어요" : "저장하지 못했어요"}
            error={message()}
          />
        )}
      </Show>
      <section class={styles.preview} aria-label="맞는 항목">
        <Errored
          fallback={(error) => (
            <p class={styles.meta}>
              <ErrorText error={error()} />
            </p>
          )}
        >
          <Loading fallback={<PreviewSkeleton />}>
            <Show when={preview()} fallback={<p class={styles.meta}>맞는 항목 없음</p>}>
              {(found) => <Preview found={found()} batch={batch()} onlyPosts={onlyPosts()} />}
            </Show>
          </Loading>
        </Errored>
      </section>
      <div class={styles.footer}>
        <Button icon="chevronLeft" onClick={() => props.onBack()}>
          뒤로
        </Button>
        <Button variant="primary" disabled={!valid() || saving()} onClick={() => void save()}>
          {batch() ? "지금 다운로드" : rule ? "저장" : "조건 추가"}
        </Button>
      </div>
    </div>
  );
}

function PreviewSkeleton() {
  return (
    <div class={skeleton.place} role="status" aria-label="맞는 항목 찾는 중">
      <div class={styles.count}>
        <Bar width="96px" />
      </div>
      <ul class={styles.matches} aria-hidden="true">
        <Repeat count={3}>
          {() => (
            <li>
              <span class={styles.title}>
                <Bar width="60%" />
              </span>
              <span class={styles.meta}>
                <Bar width="56px" />
              </span>
            </li>
          )}
        </Repeat>
      </ul>
    </div>
  );
}

function Preview(props: { found: PreviewDto; batch: boolean; onlyPosts: boolean }) {
  // Nothing counts before at least one chosen playlist was read.
  const pending = () =>
    props.found.playlists.length > 0 && props.found.playlists.every((playlist) => !playlist.read);
  return (
    <>
      <Show when={props.found.posts !== null}>
        <p class={[styles.count, styles.posts]}>
          <Icon name="fileText" size={16} />
          게시글
          <span class={styles.meta}>저장 {props.found.posts}개</span>
        </p>
      </Show>
      <Show when={!props.onlyPosts}>
        <Show
          when={!pending()}
          fallback={
            <p class={styles.count}>
              <StatusChip status="unchecked" />
            </p>
          }
        >
          <p class={styles.count}>
            {props.batch
              ? `${props.found.queueable}개 다운로드`
              : `지금 ${props.found.matched}개 맞음`}
            <Show when={props.batch && props.found.matched > props.found.queueable}>
              <span class={styles.meta}>
                {" "}
                · 이미 저장 {props.found.matched - props.found.queueable}개
              </span>
            </Show>
          </p>
          <ul class={styles.matches}>
            <For each={props.found.items} keyed={(item) => item.id}>
              {(item) => (
                <li>
                  <span class={styles.title}>{item().title}</span>
                  <Show when={item().hasMedia}>
                    <StatusChip status="saved" />
                  </Show>
                  <span class={styles.meta}>
                    <PublishedDate published={item().published} />
                  </span>
                </li>
              )}
            </For>
          </ul>
          <Show when={props.found.matched > props.found.items.length}>
            <p class={styles.meta}>외 {props.found.matched - props.found.items.length}개</p>
          </Show>
        </Show>
      </Show>
    </>
  );
}
