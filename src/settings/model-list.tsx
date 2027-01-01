import { RadioGroup } from "@ui-sdk/solid/radio";
import { createSignal, For, onFlush, Repeat, Show, useContext } from "solid-js";
import type { LanguageModel, LanguageModels } from "../desktop/bindings";
import { modelNeeds } from "../downloads/describe";
import { IconButton } from "../ui/components/button";
import { RadioRow } from "../ui/components/radio-row";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { Read } from "../ui/components/read";
import { downloadOf, DownloadNote, FileButton } from "./model-file";
import { API, chosenOf, type Models } from "./models";
import styles from "./model-list.module.css";
import { type ControlId, SettingsContext } from "./target";

/** The radio that takes the focus: the chosen one, or the first where it cannot be. */
const MODEL: ControlId = "setting-translation-model";

/** The models that translate. The radio picks one that is here, and the button brings it or deletes it. */
export function ModelList(props: { models: Models }) {
  return (
    <Read
      from={props.models.reading}
      failure="번역 모델을 읽지 못했어요"
      loading={
        <div class={skeleton.place} role="status" aria-label="번역 모델 불러오는 중">
          <SettingBox>
            {/* The app's own models and `API`. */}
            <Repeat count={3}>
              {() => <SettingRow name={<Bar width="120px" />} note={<Bar width="160px" />} />}
            </Repeat>
          </SettingBox>
        </div>
      }
    >
      {(found) => <Choices models={props.models} found={found()} />}
    </Read>
  );
}

/** Whether it can be picked. */
const usable = (model: LanguageModel) => model.state.kind === "installed" && model.lacks === null;

function Choices(props: { models: Models; found: LanguageModels }) {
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
  async function connect() {
    const opener = document.activeElement;
    const pane = opener?.closest("[role='tabpanel']");
    const top = pane?.scrollTop;
    const from = settings.target();
    // The page keeps the connection it opens with, which a change may still be saving.
    await props.models.settled();
    if (settings.target() !== from) return;
    settings.connectApi({
      saved: props.found.api,
      onLeave(changed) {
        pane?.scrollTo({ top });
        if (changed)
          void props.models
            .refresh()
            .then(() => onFlush(() => document.getElementById(MODEL)?.focus()));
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
        aria-label="번역 모델"
        value={saving() ?? chosen() ?? null}
        readOnly={props.models.busy()}
        onValueChange={(id, details) => {
          if (id === API && !props.found.api?.model) {
            details.cancel();
            void connect();
          } else if (id) void choose(id);
        }}
      >
        <For each={props.found.models} keyed={(model) => model.id}>
          {(model) => (
            <RadioRow
              value={model().id}
              id={model().id === landing() ? MODEL : undefined}
              disabled={!usable(model())}
              dimmed={model().lacks !== null}
              name={
                <>
                  {model().name}
                  <Show when={model().recommended}>
                    <StatusChip status="recommended" />
                  </Show>
                </>
              }
              note={
                <Show when={downloadOf(model().state)} fallback={modelNeeds(model())}>
                  {(download) => <DownloadNote size={model().size} download={download()} />}
                </Show>
              }
            >
              <span class={styles.action}>
                <FileButton
                  model={model()}
                  busy={props.models.busy()}
                  blocked={downloading() || model().lacks !== null}
                  onDownload={() => props.models.download(model().id)}
                  onCancel={() => props.models.cancel(model().id)}
                  onRemove={() => props.models.remove(model().id)}
                />
              </span>
            </RadioRow>
          )}
        </For>
        <RadioRow
          value={API}
          id={landing() === API ? MODEL : undefined}
          name="API"
          note={
            <Show when={props.found.api} fallback="OpenAI 호환 서버">
              {(api) => <>{[api().model, host(api().address)].filter(Boolean).join(" · ")}</>}
            </Show>
          }
        >
          <Show when={props.found.api}>
            <span class={styles.action}>
              <IconButton
                size="sm"
                variant="secondary"
                icon="edit"
                label="API 연결 수정"
                onClick={() => void connect()}
              />
            </span>
          </Show>
        </RadioRow>
      </RadioGroup>
    </SettingBox>
  );
}

function host(address: string) {
  return URL.parse(address)?.host ?? address;
}
