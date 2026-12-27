import { createMemo, Show, useContext } from "solid-js";
import type {
  ApiProblem,
  CaptionMode,
  ChatMode,
  TranslationState,
  TranslationStop,
} from "../../desktop/bindings";
import { apiProblems } from "../../downloads/api-problems";
import { modelSize } from "../../import/format";
import { SettingsContext, toControl } from "../../settings/target";
import { Button } from "../../ui/components/button";
import type { IconName } from "../../ui/components/icon";
import { Progress } from "../../ui/components/progress";
import { StatusChip } from "../../ui/components/status";
import { isKorean, TranslationContext } from "./translation";
import styles from "./status.module.css";

/** Why Korean does not come now, for the button that turned it on. */
export function troubleOf(state: TranslationState): { label: string; icon?: IconName } | undefined {
  switch (state.state) {
    case "model":
      return {
        label:
          state.percent === null
            ? "번역 모델 다운로드 중"
            : `번역 모델 다운로드 중 · ${state.percent}%`,
      };
    case "preparing":
      return { label: "번역 준비 중" };
    case "stopped":
      return { label: "번역 멈춤", icon: "warning" };
    case "ready":
      return undefined;
    default: {
      const _exhaustive: never = state;
      return _exhaustive;
    }
  }
}

/** Problems that pass or that the person solves elsewhere, after which the same request works. */
const passing: ApiProblem[] = ["unpaid", "busy", "timeout", "server", "unreachable"];

/** What went wrong, and whether trying again can fix it or another choice in Settings does. */
function stopOf(reason: TranslationStop): { text: string; fix: "retry" | "settings" } {
  switch (reason.kind) {
    case "download":
      return { text: "번역 모델을 다운로드하지 못했어요", fix: "retry" };
    case "removed":
      return { text: "번역 모델이 설치되어 있지 않아요", fix: "retry" };
    case "start":
      return { text: "번역을 시작하지 못했어요", fix: "retry" };
    case "memory":
      return { text: "비디오 메모리가 부족해요", fix: "settings" };
    case "gpu":
      return { text: "이 모델에는 GPU가 필요해요", fix: "settings" };
    case "api":
      return {
        text: apiProblems[reason.problem],
        fix: passing.includes(reason.problem) ? "retry" : "settings",
      };
    default: {
      const _exhaustive: never = reason;
      return _exhaustive;
    }
  }
}

/** Stands above the modes of a popover while Korean is on but does not come. */
export function TranslationStatus(props: { mode: CaptionMode | ChatMode }) {
  const translation = useContext(TranslationContext);
  const settings = useContext(SettingsContext);
  const state = createMemo((): TranslationState =>
    isKorean(props.mode) ? translation.state() : { state: "ready" },
  );
  const model = () => {
    const now = state();
    return now.state === "model" ? now : undefined;
  };
  const stop = () => {
    const now = state();
    return now.state === "stopped" ? stopOf(now.reason) : undefined;
  };
  return (
    <div class={styles.status} role="status">
      <Show when={model()}>
        {(found) => (
          // Each percent would be read aloud.
          <div class={styles.progress} aria-live="off">
            <Progress
              label={
                `번역 모델 다운로드 중 · ${modelSize(found().size)}` +
                (found().percent === null ? "" : ` 중 ${found().percent}%`)
              }
              value={found().percent}
              labelled
            />
          </div>
        )}
      </Show>
      <Show when={state().state === "preparing"}>
        <StatusChip status="collecting" label="번역 준비 중" />
      </Show>
      <Show when={stop()}>
        {(found) => (
          <>
            <StatusChip status="stopped" label={found().text} />
            <Show
              when={found().fix === "retry"}
              fallback={
                <Button
                  size="sm"
                  icon="settings"
                  onClick={() => settings.open(toControl("setting-translation-model"))}
                >
                  번역 설정 열기
                </Button>
              }
            >
              <Button size="sm" icon="refresh" onClick={() => void translation.retry()}>
                다시 시도
              </Button>
            </Show>
          </>
        )}
      </Show>
    </div>
  );
}
