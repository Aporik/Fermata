import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/solid/radio";
import type { JSX } from "@solidjs/web";
import { createSignal, For, onFlush, Repeat, Show, useContext } from "solid-js";
import type { LanguageModel, LanguageModels } from "../desktop/bindings";
import { modelNeeds } from "../downloads/describe";
import { modelReceived, modelSize } from "../import/format";
import { IconButton } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { Icon } from "../ui/components/icon";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { Read } from "../ui/components/read";
import { API, chosenOf, type Models } from "./models";
import styles from "./model-list.module.css";
import { type ControlId, SettingsContext } from "./target";

/** One purpose's models. The radio picks one that is here, and the button brings it or deletes it. */
export function ModelList(props: {
  models: Models;
  label: string;
  /** Names the radio that takes the focus: the chosen one, or the first where it cannot be. */
  id: ControlId;
}) {
  return (
    <Read
      from={props.models.reading}
      failure={`${props.label}을 읽지 못했어요`}
      loading={
        <div class={skeleton.place} role="status" aria-label={`${props.label} 불러오는 중`}>
          <SettingBox>
            {/* The app's own models and `API`. */}
            <Repeat count={props.models.purpose === "summary" ? 4 : 3}>
              {() => <SettingRow name={<Bar width="120px" />} note={<Bar width="160px" />} />}
            </Repeat>
          </SettingBox>
        </div>
      }
    >
      {(found) => (
        <Choices models={props.models} found={found()} label={props.label} id={props.id} />
      )}
    </Read>
  );
}

/** Whether it can be picked. */
const usable = (model: LanguageModel) => model.state.kind === "installed" && model.lacks === null;

function Choices(props: { models: Models; found: LanguageModels; label: string; id: ControlId }) {
  const settings = useContext(SettingsContext);
  const chosen = () => chosenOf(props.found);
  /** Marks a choice while it is saved. */
  const [saving, setSaving] = createSignal<string>();
  const downloading = () => props.found.models.some(({ state }) => state.kind === "downloading");
  /** The model in use can lack the GPU it was chosen for, and a disabled radio takes no focus. */
  const landing = () => {
    if (chosen() === API) return API;
    const enabled = props.found.models.filter(usable);
    return (enabled.find(({ id }) => id === chosen()) ?? enabled[0])?.id ?? API;
  };
  /** Coming back finds the list as it was, or with the new connection chosen. */
  function connect() {
    const opener = document.activeElement;
    const pane = opener?.closest("[role='tabpanel']");
    const top = pane?.scrollTop;
    settings.connectApi({
      models: props.models,
      saved: props.found.api,
      onLeave(changed) {
        pane?.scrollTo({ top });
        if (changed)
          void props.models.reading
            .reload()
            .then(() => onFlush(() => document.getElementById(props.id)?.focus()));
        else if (opener instanceof HTMLElement) opener.focus();
      },
    });
  }
  async function choose(id: string) {
    setSaving(id);
    await props.models.choose(id);
    setSaving(undefined);
  }
  return (
    <SettingBox>
      <RadioGroup
        aria-label={props.label}
        value={saving() ?? chosen() ?? null}
        readOnly={props.models.busy()}
        onValueChange={(id, details) => {
          if (id === API && !props.found.api?.model) {
            details.cancel();
            connect();
          } else if (id) void choose(id);
        }}
      >
        <For each={props.found.models} keyed={(model) => model.id}>
          {(model) => (
            <div class={styles.row}>
              <Choice
                value={model().id}
                id={model().id === landing() ? props.id : undefined}
                disabled={!usable(model())}
                lacking={model().lacks !== null}
                name={
                  <>
                    {model().name}
                    <Show when={model().recommended}>
                      <StatusChip status="recommended" />
                    </Show>
                  </>
                }
                note={
                  <Show when={downloadOf(model())} fallback={modelNeeds(model())}>
                    {(download) => <DownloadNote size={model().size} download={download()} />}
                  </Show>
                }
              />
              <FileButton models={props.models} model={model()} waits={downloading()} />
            </div>
          )}
        </For>
        <div class={styles.row}>
          <Choice
            value={API}
            id={landing() === API ? props.id : undefined}
            name="API"
            note={
              <Show when={props.found.api} fallback="OpenAI 호환 서버">
                {(api) => <>{[api().model, host(api().address)].filter(Boolean).join(" · ")}</>}
              </Show>
            }
          />
          <Show when={props.found.api}>
            <span class={styles.action}>
              <IconButton size="sm" icon="edit" label="API 연결 수정" onClick={connect} />
            </span>
          </Show>
        </div>
      </RadioGroup>
    </SettingBox>
  );
}

type Download = Extract<LanguageModel["state"], { kind: "downloading" }>;

const downloadOf = ({ state }: LanguageModel) => (state.kind === "downloading" ? state : undefined);

function DownloadNote(props: { size: number; download: Download }) {
  return (
    <Show
      when={!props.download.retrying}
      fallback={
        <span class={styles.failed} data-tone="warning">
          <Icon name="refresh" size={14} />
          <span>다운로드하지 못했어요 · 잠시 후 다시 시도해요</span>
        </span>
      }
    >
      <Show when={props.download.percent !== null} fallback="준비 중">
        <span class={styles.received}>
          {modelReceived(props.size, props.download.percent ?? 0)}
        </span>
        {` / ${modelSize(props.size)} · ${props.download.percent}%`}
      </Show>
    </Show>
  );
}

/** Circles the button of a download. The app does not tell a wait from a check of the file. */
function Ring(props: { name: string; download: Download }) {
  const spins = () => !props.download.retrying && props.download.percent === null;
  return (
    <span
      class={styles.ring}
      role="progressbar"
      aria-label={`${props.name} 다운로드`}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={props.download.percent ?? undefined}
      aria-valuetext={props.download.retrying ? "다시 시도 대기 중" : undefined}
      aria-busy={spins() ? "true" : undefined}
    >
      <svg viewBox="0 0 34 34" aria-hidden="true">
        <circle cx="17" cy="17" r="15.875" />
        <Show when={!props.download.retrying}>
          <circle
            class={styles.arc}
            cx="17"
            cy="17"
            r="15.875"
            pathLength="100"
            data-indeterminate={spins() ? "" : undefined}
            style={{ "--share": props.download.percent ?? 25 }}
          />
        </Show>
      </svg>
    </span>
  );
}

const fileActions = {
  absent: { label: "다운로드", icon: "download" },
  downloading: { label: "다운로드 취소", icon: "close" },
  installed: { label: "삭제", icon: "trash" },
} as const;

/** One button through every state, so it keeps the focus. */
function FileButton(props: {
  models: Models;
  model: LanguageModel;
  /** A model of the same purpose downloads, and only one does at a time. */
  waits: boolean;
}) {
  const action = () => fileActions[props.model.state.kind];
  const [acting, setActing] = createSignal(false);
  /** The pressed button stays enabled, as a disabled one loses the focus. */
  const disabled = () =>
    props.model.state.kind === "absent" &&
    (props.waits || props.model.lacks !== null || (props.models.busy() && !acting()));
  async function press() {
    if (acting()) return;
    setActing(true);
    await act();
    setActing(false);
  }
  async function act() {
    const { id, name, size, state } = props.model;
    if (state.kind === "absent") return props.models.download(id);
    if (state.kind === "downloading") return props.models.cancel(id);
    const agreed = await confirm({
      title: `${name} 모델을 삭제할까요?`,
      description: `${modelSize(size)}를 다시 다운로드해야 쓸 수 있어요.`,
      confirmLabel: "삭제",
      danger: true,
    });
    if (agreed) await props.models.remove(id);
  }
  return (
    <span class={styles.action}>
      <IconButton
        size="sm"
        icon={action().icon}
        label={`${props.model.name} ${action().label}`}
        hint={action().label}
        disabled={disabled()}
        onClick={() => void press()}
      />
      <Show when={downloadOf(props.model)}>
        {(download) => <Ring name={props.model.name} download={download()} />}
      </Show>
    </span>
  );
}

function Choice(props: {
  value: string;
  id?: string;
  disabled?: boolean;
  /** This PC cannot run it, whether it is here or not. */
  lacking?: boolean;
  name: JSX.Element;
  note: JSX.Element;
}) {
  return (
    <Radio
      class={styles.option}
      data-lacking={props.lacking ? "" : undefined}
      id={props.id}
      value={props.value}
      disabled={props.disabled}
    >
      <span class={styles.dot}>
        <RadioIndicator />
      </span>
      <span class={styles.words}>
        <span class={styles.name}>{props.name}</span>
        <span class={styles.note}>{props.note}</span>
      </span>
    </Radio>
  );
}

function host(address: string) {
  return URL.parse(address)?.host ?? address;
}
