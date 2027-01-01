import { toast } from "@ui-sdk/solid/toast";
import { createSignal, onSettled } from "solid-js";
import type { LanguageModels } from "../desktop/bindings";
import type { DownloadsSource } from "../downloads/source";
import { createReading } from "../ui/reading";

/** How often a download's progress is read. */
const POLL_MS = 1000;

/** Stands for the API connection beside the IDs of the models. */
export const API = "api";

export type Models = ReturnType<typeof createModels>;

/** What translates for this PC, a local model or one behind an API, kept up to date. */
export function createModels(source: () => DownloadsSource) {
  const reading = createReading({ read: () => source().languageModels() });
  const [waiting, setWaiting] = createSignal(0);
  /** The last change. The next one starts after it, so a click during one is not lost. */
  let last = Promise.resolve();
  function refresh(act?: () => Promise<void>) {
    last = last.then(async () => {
      await act?.();
      await reading.reload();
    });
    return last;
  }
  onSettled(() => {
    const timer = setInterval(() => {
      // The first read waits for the device list, which can take longer than a turn, and one that
      // failed waits for the person.
      if (reading.value() && !reading.pending()) void reading.reload();
    }, POLL_MS);
    return () => clearInterval(timer);
  });
  async function change(act: () => Promise<void>, failure: string) {
    setWaiting((count) => count + 1);
    await refresh(() => act().catch(() => void toast.error(failure)));
    setWaiting((count) => count - 1);
  }
  return {
    source,
    reading,
    busy: () => waiting() > 0,
    /** Reads again, once the changes made so far are done. */
    refresh: () => refresh(),
    /** Resolves once the reading shows the changes made so far. */
    settled: () => last,
    choose: (id: string) =>
      change(
        () => (id === API ? source().chooseLanguageApi() : source().chooseLanguageModel(id)),
        "설정을 저장하지 못했어요.",
      ),
    download: (id: string) =>
      change(() => source().downloadLanguageModel(id), "모델 다운로드를 시작하지 못했어요."),
    cancel: (id: string) =>
      change(() => source().cancelLanguageModel(id), "모델 다운로드를 취소하지 못했어요."),
    remove: (id: string) =>
      change(() => source().removeLanguageModel(id), "모델을 삭제하지 못했어요."),
  };
}

/** The ID of the model in use, or [`API`]. */
export const chosenOf = ({ api, selected }: LanguageModels) =>
  api?.selected ? API : (selected ?? undefined);
