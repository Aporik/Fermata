import { createMemo, createSignal, Errored, For, Loading, onSettled, Show } from "solid-js";
import type {
  ChannelPlanDto,
  ConditionDto,
  KindDto,
  PreviewDto,
  RuleDto,
  RuleInputDto,
} from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { Combobox } from "../ui/components/combobox";
import { Field } from "../ui/components/field";
import { Icon } from "../ui/components/icon";
import { Segmented } from "../ui/components/segmented";
import { Select } from "../ui/components/select";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import {
  actionChoice,
  actionOf,
  actions,
  itemKinds,
  kinds,
  playlistId,
  postActions,
  qualities,
  qualityOf,
  type ActionChoice,
  type PlansSource,
  type QualityChoice,
} from "./plans";
import styles from "./download-dialog.module.css";

type Mode = "rule" | "batch";
type Scope = "channel" | "playlists";
/** What the editor opens with, read once when it opens. */
export type Editing = {
  /** The edited rule and its place, absent for a new rule or batch. */
  rule?: { index: number; rule: RuleDto };
  condition: ConditionDto;
};

/** The playlists of the plan's linked channels, or why there are none. */
type Choices =
  | { state: "loading" }
  | { state: "failed" }
  | { state: "ready"; list: [string, string][] };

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
  const pickedIds = () => picked() ?? props.plan.sources.map((source) => source.id);
  const [chosenKinds, setKinds] = createSignal<KindDto[]>(
    initial.kinds.length ? initial.kinds : itemKinds,
  );
  const [playlists, setPlaylists] = createSignal<string[]>(initial.playlists ?? []);
  const [words, setWords] = createSignal(initial.words.join(", "));
  const [action, setAction] = createSignal<ActionChoice>(rule ? actionChoice(rule.action) : "best");
  const [choices, setChoices] = createSignal<Choices>();
  const [query, setQuery] = createSignal("");
  const [badUrl, setBadUrl] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();

  const onlyPosts = () =>
    scope() === "channel" && chosenKinds().length === 1 && chosenKinds()[0] === "posts";
  const condition = createMemo<ConditionDto>(() => {
    const list = words()
      .split(",")
      .map((word) => word.trim())
      .filter(Boolean);
    if (scope() === "playlists")
      return { sources: null, kinds: [], words: list, playlists: playlists() };
    const chosen = kinds.map((kind) => kind.value).filter((kind) => chosenKinds().includes(kind));
    const everyItem = itemKinds.every((kind) => chosen.includes(kind));
    return {
      sources: everySource()
        ? null
        : props.plan.sources.filter((source) => pickedIds().includes(source.id)),
      // Empty takes every item kind and never posts.
      kinds: everyItem && !chosen.includes("posts") ? [] : chosen,
      words: onlyPosts() ? [] : list,
    };
  });
  const valid = () =>
    scope() === "playlists"
      ? playlists().length > 0
      : chosenKinds().length > 0 && (everySource() || pickedIds().length > 0);
  const preview = createMemo(() =>
    valid() ? props.source.preview(props.plan.id, condition()) : null,
  );
  const batch = () => mode() === "batch";
  const quality = (): QualityChoice => {
    const choice = action();
    return choice === "skip" ? "best" : choice;
  };

  function loadChoices() {
    if (choices()) return;
    setChoices({ state: "loading" });
    Promise.all(props.plan.sources.map((source) => props.source.channelPlaylists(source))).then(
      (lists) =>
        setChoices({
          state: "ready",
          // Two linked channels can list one playlist.
          list: [...new Map(lists.flat()).entries()],
        }),
      () => setChoices({ state: "failed" }),
    );
  }
  onSettled(() => {
    if (scope() === "playlists") loadChoices();
  });

  const name = (id: string) => {
    const current = choices();
    return current?.state === "ready"
      ? current.list.find(([other]) => other === id)?.[1]
      : undefined;
  };
  // One object per playlist, so the list keeps its rows while the choice changes.
  const every = createMemo(() => {
    const current = choices();
    return current?.state === "ready"
      ? current.list.map(([id, label]) => ({ value: id, label }))
      : [];
  });
  const options = () => every().filter((option) => !playlists().includes(option.value));
  function add(id: string) {
    setPlaylists((list) => (list.includes(id) ? list : [...list, id]));
    setQuery("");
    setBadUrl(false);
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
            { value: "channel", label: "채널", icon: "film" },
            { value: "playlists", label: "재생목록", icon: "playlist" },
          ]}
          onChange={(value) => {
            setScope(value);
            if (value === "playlists") loadChoices();
          }}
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
                    {(source) => (
                      <Switch
                        label={source.id}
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
          <Combobox
            label="재생목록 이름 또는 URL"
            query={query()}
            onQueryChange={(value) => {
              setQuery(value);
              setBadUrl(false);
            }}
            options={options()}
            optionIcon="playlist"
            onSelect={add}
            createLabel="URL로 추가"
            onCreate={() => {
              const id = playlistId(query());
              if (id) add(id);
              else setBadUrl(true);
            }}
          />
          <Show when={badUrl()}>
            <p class={styles.meta} data-tone="danger">
              재생목록 URL이 아니에요
            </p>
          </Show>
          <Show when={choices()?.state === "loading"}>
            <p class={styles.meta}>채널 재생목록 불러오는 중</p>
          </Show>
          <Show when={choices()?.state === "failed"}>
            <p class={styles.meta}>채널 재생목록을 불러오지 못했어요</p>
          </Show>
          <Show when={playlists().length}>
            <ul class={styles.chosen}>
              <For each={playlists()}>
                {(id) => (
                  <li class={styles.row}>
                    <Icon name="playlist" />
                    <Loading fallback={<span class={styles.title}>{name(id) ?? id}</span>}>
                      <PlaylistState id={id} name={name(id)} preview={preview()} />
                    </Loading>
                    <IconButton
                      icon="close"
                      label="빼기"
                      onClick={() => setPlaylists((list) => list.filter((other) => other !== id))}
                    />
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </fieldset>
      </Show>
      <Field
        label="제목에 들어 있는 말"
        description="쉼표로 나눠요"
        value={words()}
        disabled={onlyPosts()}
        onValueChange={(value: string) => setWords(value)}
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
          <Alert tone="danger" title="저장하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <section class={styles.preview} aria-label="맞는 항목">
        <Errored fallback={(error) => <p class={styles.meta}>{String(error())}</p>}>
          <Loading fallback={<p class={styles.meta}>찾는 중</p>}>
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
          {batch() ? "지금 저장" : rule ? "저장" : "추가"}
        </Button>
      </div>
    </div>
  );
}

/** A chosen playlist's name, and whether a read has counted it yet. */
function PlaylistState(props: { id: string; name?: string; preview: PreviewDto | null }) {
  const state = () => props.preview?.playlists.find((playlist) => playlist.id === props.id);
  return (
    <>
      <span class={styles.title}>{state()?.name ?? props.name ?? props.id}</span>
      <Show when={state() && !state()?.read}>
        <StatusChip status="unchecked" />
      </Show>
    </>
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
          <span class={styles.meta}>보존 {props.found.posts}개</span>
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
            {props.batch ? `${props.found.queueable}개 저장` : `지금 ${props.found.matched}개 맞음`}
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
                  <span class={styles.meta}>{formatPublished(item().published).label}</span>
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
