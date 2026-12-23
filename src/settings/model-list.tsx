import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/solid/radio";
import type { JSX } from "@solidjs/web";
import { createEffect, createSignal, For, onFlush, Repeat, Show, useContext } from "solid-js";
import type { LanguageModel, LanguageModels } from "../desktop/bindings";
import { modelNeeds } from "../downloads/describe";
import { ModelProgress } from "../downloads/transcripts";
import { modelSize } from "../import/format";
import { Button, IconButton } from "../ui/components/button";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { Read } from "../ui/components/read";
import { API, chosenOf, type Models } from "./models";
import styles from "./model-list.module.css";
import { type ControlId, SettingsContext } from "./target";

/**
 * One purpose's models as radios. A change can fetch gigabytes and the arrow keys move a radio, so
 * a choice waits for `바꾸기`.
 */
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

function Choices(props: { models: Models; found: LanguageModels; label: string; id: ControlId }) {
  const settings = useContext(SettingsContext);
  /** The choice that waits for `바꾸기`. */
  const [asked, setAsked] = createSignal<string>();
  const chosen = () => chosenOf(props.found);
  const marked = () => asked() ?? chosen();
  const change = () => {
    const id = asked();
    return id === undefined || id === chosen() ? undefined : id;
  };
  const model = (id: string | undefined) => props.found.models.find((model) => model.id === id);
  /** The model in use can lack the GPU it was chosen for, and a disabled radio takes no focus. */
  const landing = () => {
    const id = marked();
    if (id === API || model(id)?.lacks === null) return id;
    return props.found.models.find((model) => model.lacks === null)?.id ?? API;
  };
  const land = () => document.getElementById(props.id);
  // The question would lie over the last models of a list longer than the window.
  createEffect(change, (id) => {
    if (id !== undefined) land()?.scrollIntoView({ block: "nearest" });
  });
  /** Its buttons take the focus with them when the question goes. */
  function answer() {
    setAsked(undefined);
    onFlush(() => land()?.focus());
  }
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
        if (changed) void props.models.reading.reload().then(answer);
        else if (opener instanceof HTMLElement) opener.focus();
      },
    });
  }
  async function agree(id: string) {
    if (id === API && !props.found.api?.model) return connect();
    await props.models.choose(id);
    answer();
  }
  return (
    <SettingBox>
      <RadioGroup
        aria-label={props.label}
        value={marked()}
        readOnly={props.models.busy()}
        onValueChange={(id) => setAsked(id ?? undefined)}
      >
        <For each={props.found.models} keyed={(model) => model.id}>
          {(model) => (
            <Choice
              value={model().id}
              id={model().id === landing() ? props.id : undefined}
              disabled={model().lacks !== null}
              // The old model works until the new one is here.
              used={
                model().id !== marked() &&
                (props.found.download ? model().installed : model().id === chosen())
              }
              name={
                <>
                  {model().name}
                  <Show when={model().recommended}>
                    <StatusChip status="recommended" />
                  </Show>
                </>
              }
              note={modelNeeds(model())}
            >
              <Show when={model().id === chosen() && props.found.download}>
                {(download) => (
                  <ModelProgress retrying={download().retrying} percent={download().percent} />
                )}
              </Show>
            </Choice>
          )}
        </For>
        <div class={styles.api}>
          <Choice
            value={API}
            id={landing() === API ? props.id : undefined}
            used={chosen() === API && marked() !== API}
            name="API"
            note={
              <Show when={props.found.api} fallback="OpenAI 호환 서버">
                {(api) => <>{[api().model, host(api().address)].filter(Boolean).join(" · ")}</>}
              </Show>
            }
          />
          <Show when={props.found.api}>
            <IconButton size="sm" icon="edit" label="API 연결 수정" onClick={connect} />
          </Show>
        </div>
      </RadioGroup>
      <Show when={change()}>
        {(id) => (
          <div class={styles.question} role="group" aria-label="모델 바꾸기">
            <Question
              model={model(id())}
              installed={props.found.models.filter((model) => model.installed)}
            />
            <Button size="sm" variant="outline" disabled={props.models.busy()} onClick={answer}>
              취소
            </Button>
            <Button size="sm" variant="primary" onClick={() => agree(id())}>
              바꾸기
            </Button>
          </div>
        )}
      </Show>
    </SettingBox>
  );
}

function Choice(props: {
  value: string;
  id?: string;
  disabled?: boolean;
  /** In use while another choice is marked. The mark says it otherwise. */
  used: boolean;
  name: JSX.Element;
  note: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <Radio class={styles.option} id={props.id} value={props.value} disabled={props.disabled}>
      <span class={styles.dot}>
        <RadioIndicator />
      </span>
      <span class={styles.words}>
        <span class={styles.name}>{props.name}</span>
        <span class={styles.note}>{props.note}</span>
        {props.children}
      </span>
      <Show when={props.used}>
        <span class={styles.used}>사용 중</span>
      </Show>
    </Radio>
  );
}

/** What the change costs, before it is made. A model that is here already costs nothing. */
function Question(props: {
  /** `undefined` for the API. */
  model?: LanguageModel;
  /** What a new model replaces, once it is here. */
  installed: LanguageModel[];
}) {
  const cost = () => {
    const model = props.model;
    if (!model) return "이 PC 대신 API로 처리해요.";
    if (model.installed) return undefined;
    const size = modelSize(model.size);
    const replaced = props.installed.map(({ name }) => name).join(", ");
    return replaced
      ? `${size}를 새로 다운로드하고, 끝나면 ${replaced} 파일은 지워요.`
      : `${size}를 새로 다운로드해요.`;
  };
  return (
    <div class={styles.words} role="status">
      <span class={styles.name}>
        {props.model ? `${props.model.name} 모델로` : "API로"} 바꿀까요?
      </span>
      <Show when={cost()}>{(cost) => <span class={styles.note}>{cost()}</span>}</Show>
    </div>
  );
}

function host(address: string) {
  return URL.parse(address)?.host ?? address;
}
