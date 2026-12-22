import { toast } from "@ui-sdk/solid/toast";
import { createSignal, onSettled } from "solid-js";
import type { LanguageModels, ModelPurpose } from "../desktop/bindings";
import type { DownloadsSource } from "../downloads/source";
import { createReading } from "../ui/reading";

/** How often a download's progress is read. */
const POLL_MS = 1000;

/** Stands for the API connection beside the IDs of the models. */
export const API = "api";

export type Models = ReturnType<typeof createModels>;

/** What does one purpose's work for this PC, a local model or one behind an API, kept up to date. */
export function createModels(purpose: ModelPurpose, source: () => DownloadsSource) {
  const reading = createReading({ read: () => source().languageModels(purpose) });
  const [busy, setBusy] = createSignal(false);
  onSettled(() => {
    const timer = setInterval(() => {
      // The first read waits for the device list, which can take longer than a turn, and one that
      // failed waits for the person.
      if (reading.value() && !reading.pending()) void reading.reload();
    }, POLL_MS);
    return () => clearInterval(timer);
  });
  return {
    purpose,
    source,
    reading,
    busy,
    async choose(id: string) {
      if (busy()) return;
      setBusy(true);
      try {
        await (id === API
          ? source().chooseLanguageApi(purpose)
          : source().chooseLanguageModel(purpose, id));
        await reading.reload();
      } catch {
        toast.error("설정을 저장하지 못했어요.");
      } finally {
        setBusy(false);
      }
    },
  };
}

/** The chosen model's ID, or [`API`]. */
export const chosenOf = ({ api, selected }: LanguageModels) =>
  api?.selected ? API : (selected ?? undefined);

/** The chosen model's name, or that it is on its way. */
export function describeModels({ api, download, models, selected }: LanguageModels): string {
  if (download)
    return download.percent === null ? "모델 받는 중" : `모델 받는 중 ${download.percent}%`;
  if (api?.selected) return api.model ? `API · ${api.model}` : "API";
  return models.find((model) => model.id === selected)?.name ?? "선택 안 함";
}
