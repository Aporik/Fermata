import { toast } from "@ui-sdk/solid/toast";
import {
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  onSettled,
  refresh,
  Repeat,
  Show,
} from "solid-js";
import type { ModelPurpose } from "../desktop/bindings";
import { modelNeeds } from "../downloads/describe";
import type { DownloadsSource } from "../downloads/source";
import { ModelProgress } from "../downloads/transcripts";
import { Alert } from "../ui/components/alert";
import { Button, ButtonPlace, IconButton } from "../ui/components/button";
import { SectionHead } from "../ui/components/heading";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { ApiDialog } from "./api-dialog";
import styles from "./settings-screen.module.css";

/** What does one purpose's work for this PC, a local model or one behind an API. */
export function ModelsSection(props: {
  purpose: ModelPurpose;
  /** What the section is called, such as `요약 모델`. */
  title: string;
  source: DownloadsSource;
}) {
  let reading = false;
  const found = createMemo(async () => {
    reading = true;
    try {
      return await props.source.languageModels(props.purpose);
    } finally {
      reading = false;
    }
  });
  const [busy, setBusy] = createSignal(false);
  const [connecting, setConnecting] = createSignal(false);
  onSettled(() => {
    const timer = setInterval(() => {
      // The first read waits for the device list, which can take longer than a turn.
      if (!reading) void refresh(found);
    }, 1000);
    return () => clearInterval(timer);
  });
  async function choose(save: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    try {
      await save();
      await refresh(found);
    } catch {
      toast.error("설정을 저장하지 못했어요.");
    } finally {
      setBusy(false);
    }
  }
  return (
    <section class={styles.section}>
      <SectionHead>{props.title}</SectionHead>
      <Errored fallback={<Alert tone="danger" title={`${props.title}을 읽지 못했어요`} />}>
        <Loading
          fallback={
            <div
              class={[styles.entries, skeleton.place]}
              role="status"
              aria-label={`${props.title} 불러오는 중`}
            >
              {/* The app's own models and `API`. */}
              <Repeat count={props.purpose === "summary" ? 4 : 3}>
                {() => (
                  <div class={styles.entry} aria-hidden="true">
                    <div class={styles.model}>
                      <span class={styles.name}>
                        <Bar width="120px" />
                      </span>
                      <span class={styles.meta}>
                        <Bar width="160px" />
                      </span>
                    </div>
                    <ButtonPlace size="sm">선택</ButtonPlace>
                  </div>
                )}
              </Repeat>
            </div>
          }
        >
          <ul class={styles.entries}>
            <For each={found().models} keyed={(model) => model.id}>
              {(model) => (
                <li class={styles.entry}>
                  <div class={styles.model}>
                    <span class={styles.name}>
                      <strong>{model().name}</strong>
                      <Show when={model().recommended}>
                        <StatusChip status="recommended" />
                      </Show>
                    </span>
                    <span class={styles.meta}>{modelNeeds(model())}</span>
                    <Show when={model().id === found().selected && found().download}>
                      {(download) => (
                        <ModelProgress
                          retrying={download().retrying}
                          percent={download().percent}
                        />
                      )}
                    </Show>
                  </div>
                  <ChooseButton
                    name={model().name}
                    chosen={model().id === found().selected}
                    disabled={model().lacks !== null}
                    choose={() =>
                      void choose(() => props.source.chooseLanguageModel(props.purpose, model().id))
                    }
                  />
                </li>
              )}
            </For>
            <li class={styles.entry}>
              <div class={styles.model}>
                <span class={styles.name}>
                  <strong>API</strong>
                </span>
                <span class={styles.meta}>
                  <Show when={found().api} fallback="OpenAI 호환 서버">
                    {(api) => <>{[api().model, host(api().address)].filter(Boolean).join(" · ")}</>}
                  </Show>
                </span>
              </div>
              <Show when={found().api}>
                <IconButton
                  size="sm"
                  icon="edit"
                  label="API 연결 수정"
                  onClick={() => setConnecting(true)}
                />
              </Show>
              <ChooseButton
                name="API"
                chosen={found().api?.selected ?? false}
                choose={() =>
                  found().api?.model
                    ? void choose(() => props.source.chooseLanguageApi(props.purpose))
                    : setConnecting(true)
                }
              />
            </li>
          </ul>
          <Show when={connecting()}>
            <ApiDialog
              purpose={props.purpose}
              source={props.source}
              saved={found().api}
              onClose={() => setConnecting(false)}
              onSaved={() => {
                setConnecting(false);
                void refresh(found);
              }}
            />
          </Show>
        </Loading>
      </Errored>
    </section>
  );
}

function ChooseButton(props: {
  name: string;
  chosen: boolean;
  disabled?: boolean;
  choose: () => void;
}) {
  return (
    <Button
      size="sm"
      variant={props.chosen ? "ghost" : "secondary"}
      icon={props.chosen ? "check" : undefined}
      aria-label={props.name + " 선택"}
      aria-pressed={props.chosen ? "true" : "false"}
      disabled={props.disabled && !props.chosen}
      onClick={() => !props.chosen && props.choose()}
    >
      {props.chosen ? "선택됨" : "선택"}
    </Button>
  );
}

function host(address: string) {
  return URL.parse(address)?.host ?? address;
}
