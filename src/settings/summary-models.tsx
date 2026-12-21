import { toast } from "@ui-sdk/solid/toast";
import {
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  onSettled,
  refresh,
  Show,
} from "solid-js";
import type { DownloadsSource } from "../downloads/source";
import { ModelProgress } from "../downloads/transcripts";
import { bytes } from "../import/format";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { SectionHead } from "../ui/components/heading";
import { StatusChip } from "../ui/components/status";
import { ApiDialog } from "./api-dialog";
import styles from "./settings-screen.module.css";

/** What writes this PC's summaries, a local model or one behind an API. */
export function SummaryModelsSection(props: { source: DownloadsSource }) {
  let reading = false;
  const found = createMemo(async () => {
    reading = true;
    try {
      return await props.source.summaryModels();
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
      <SectionHead>요약 모델</SectionHead>
      <Errored fallback={<Alert tone="danger" title="요약 모델을 읽지 못했어요" />}>
        <Loading
          fallback={
            <div class={styles.entries} role="status" aria-label="요약 모델 불러오는 중">
              <For each={Array.from({ length: 3 })}>{() => <div class={styles.place} />}</For>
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
                    <span class={styles.meta}>
                      {bytes(model().size)} · 메모리 {bytes(model().memory)}
                    </span>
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
                    choose={() => void choose(() => props.source.chooseSummaryModel(model().id))}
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
                    ? void choose(() => props.source.chooseSummaryApi())
                    : setConnecting(true)
                }
              />
            </li>
          </ul>
          <Show when={connecting()}>
            <ApiDialog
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

function ChooseButton(props: { name: string; chosen: boolean; choose: () => void }) {
  return (
    <Button
      size="sm"
      variant={props.chosen ? "ghost" : "secondary"}
      icon={props.chosen ? "check" : undefined}
      aria-label={props.name + " 선택"}
      aria-pressed={props.chosen ? "true" : "false"}
      onClick={() => !props.chosen && props.choose()}
    >
      {props.chosen ? "선택됨" : "선택"}
    </Button>
  );
}

function host(address: string) {
  return URL.parse(address)?.host ?? address;
}
