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
import { Button } from "../ui/components/button";
import { SectionHead } from "../ui/components/heading";
import { StatusChip } from "../ui/components/status";
import styles from "./settings-screen.module.css";

/** The model that writes this PC's summaries. */
export function SummaryModelsSection(props: { source: DownloadsSource }) {
  const found = createMemo(() => props.source.summaryModels());
  const [busy, setBusy] = createSignal(false);
  onSettled(() => {
    const timer = setInterval(() => void refresh(found), 1000);
    return () => clearInterval(timer);
  });
  async function choose(id: string) {
    setBusy(true);
    try {
      await props.source.chooseSummaryModel(id);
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
        <Loading>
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
                  <Show
                    when={model().id === found().selected}
                    fallback={
                      <Button
                        size="sm"
                        aria-label={model().name + " 선택"}
                        disabled={busy()}
                        onClick={() => void choose(model().id)}
                      >
                        선택
                      </Button>
                    }
                  >
                    <StatusChip status="selected" />
                  </Show>
                </li>
              )}
            </For>
          </ul>
        </Loading>
      </Errored>
    </section>
  );
}
