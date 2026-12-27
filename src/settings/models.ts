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
  async function change(act: () => Promise<void>, failure: string) {
    if (busy()) return;
    setBusy(true);
    try {
      await act();
      await reading.reload();
    } catch {
      toast.error(failure);
    } finally {
      setBusy(false);
    }
  }
  return {
    purpose,
    source,
    reading,
    busy,
    choose: (id: string) =>
      change(
        () =>
          id === API
            ? source().chooseLanguageApi(purpose)
            : source().chooseLanguageModel(purpose, id),
        "설정을 저장하지 못했어요.",
      ),
    download: (id: string) =>
      change(
        () => source().downloadLanguageModel(purpose, id),
        "모델 다운로드를 시작하지 못했어요.",
      ),
    /** Cancels a download or deletes an installed model. */
    remove: (id: string) =>
      change(() => source().removeLanguageModel(purpose, id), "모델을 삭제하지 못했어요."),
  };
}

/** The ID of the model in use, or [`API`]. */
export const chosenOf = ({ api, selected }: LanguageModels) =>
  api?.selected ? API : (selected ?? undefined);

/** The model in use needs more GPU memory than this PC has, as after a change of its GPU. */
export const lacksMemory = ({ models, selected }: LanguageModels) =>
  models.some((model) => model.id === selected && model.lacks !== null);
