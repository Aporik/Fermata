import { toast } from "@ui-sdk/solid/toast";
import { createSignal, onSettled } from "solid-js";
import type { LanguageModels, ModelPurpose } from "../desktop/bindings";
import type { DownloadsSource } from "../downloads/source";
import { createReading } from "../ui/reading";

/** How often a download's progress is read. */
const POLL_MS = 1000;

/** Stands for the API connection beside the IDs of the models. */
export const API = "api";

export type Models = ReturnType<typeof createModels>["summary"];

/**
 * What does each purpose's work for this PC, a local model or one behind an API, kept up to date.
 * Both share one API connection, so a change for one reads both again.
 */
export function createModels(source: () => DownloadsSource) {
  const readings = {
    summary: createReading({ read: () => source().languageModels("summary") }),
    translation: createReading({ read: () => source().languageModels("translation") }),
  };
  /** The last change. The next one starts after it, so a click during one is not lost. */
  let last = Promise.resolve();
  function refresh(act?: () => Promise<void>) {
    last = last.then(async () => {
      await act?.();
      await Promise.all([readings.summary.reload(), readings.translation.reload()]);
    });
    return last;
  }
  onSettled(() => {
    const timer = setInterval(() => {
      for (const reading of [readings.summary, readings.translation]) {
        // The first read waits for the device list, which can take longer than a turn, and one that
        // failed waits for the person.
        if (reading.value() && !reading.pending()) void reading.reload();
      }
    }, POLL_MS);
    return () => clearInterval(timer);
  });
  function modelsFor(purpose: ModelPurpose) {
    const [waiting, setWaiting] = createSignal(0);
    async function change(act: () => Promise<void>, failure: string) {
      setWaiting((count) => count + 1);
      await refresh(() => act().catch(() => void toast.error(failure)));
      setWaiting((count) => count - 1);
    }
    return {
      purpose,
      source,
      reading: readings[purpose],
      busy: () => waiting() > 0,
      /** Reads both purposes again, once the changes made so far are done. */
      refresh: () => refresh(),
      /** Resolves once both readings show the changes made so far. */
      settled: () => last,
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
      cancel: (id: string) =>
        change(
          () => source().cancelLanguageModel(purpose, id),
          "모델 다운로드를 취소하지 못했어요.",
        ),
      remove: (id: string) =>
        change(() => source().removeLanguageModel(purpose, id), "모델을 삭제하지 못했어요."),
    };
  }
  return { summary: modelsFor("summary"), translation: modelsFor("translation") };
}

/** The ID of the model in use, or [`API`]. */
export const chosenOf = ({ api, selected }: LanguageModels) =>
  api?.selected ? API : (selected ?? undefined);
