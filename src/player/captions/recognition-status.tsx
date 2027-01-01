import { createEffect, createMemo, Match, Show, Switch, useContext } from "solid-js";
import type { RecognitionFailure } from "../../desktop/bindings";
import { modelSize } from "../../import/format";
import { DownloadNote } from "../../settings/model-file";
import { SettingsContext, toControl } from "../../settings/target";
import { Button } from "../../ui/components/button";
import type { IconName } from "../../ui/components/icon";
import { followSize } from "../../ui/components/popover";
import { Progress } from "../../ui/components/progress";
import { StatusChip } from "../../ui/components/status";
import { formatWhen } from "../../ui/format";
import { followModel, type PageRecognition, type RecognitionView } from "./recognition";
import styles from "./recognition-status.module.css";

const failures = {
  start: "음성 인식을 시작하지 못했어요",
  sound: "소리를 읽지 못했어요",
  save: "자막을 저장하지 못했어요",
} satisfies Record<RecognitionFailure, string>;

type Act = "make" | "stop" | "settings";

const stop = { act: "stop", label: "자막 만들기 멈추기", icon: "close" } as const;

/** What the person can do in each state. */
const buttons: Partial<
  Record<RecognitionView["show"], { act: Act; label: string; icon: IconName }>
> = {
  offer: { act: "make", label: "이 PC에서 자막 만들기", icon: "captions" },
  absent: { act: "settings", label: "음성 인식 설정 열기", icon: "settings" },
  preparing: stop,
  working: stop,
  rest: { act: "make", label: "자막 이어서 만들기", icon: "captions" },
  failed: { act: "make", label: "다시 시도", icon: "refresh" },
};

/** How the captions that this PC makes stand, with the one thing to do about it. */
export function RecognitionStatus(props: { recognition: PageRecognition }) {
  const settings = useContext(SettingsContext);
  followModel(() => props.recognition);
  const view = () => props.recognition.view();
  const download = () => {
    const now = view();
    return now?.show === "downloading" ? now : undefined;
  };
  const working = () => {
    const now = view();
    return now?.show === "working" ? now : undefined;
  };
  const failure = () => {
    const now = view();
    return now?.show === "failed" ? failures[now.reason] : undefined;
  };
  // A percent changes no size.
  const size = createMemo(() =>
    [view()?.show, props.recognition.expected(), props.recognition.askAt()].join(),
  );
  createEffect(size, () => followSize());
  const button = () => {
    const now = view();
    return now && buttons[now.show];
  };
  function press(event: MouseEvent) {
    // The second click of a double click would undo the first.
    if (event.detail > 1) return;
    const act = button()?.act;
    if (act === "make") void props.recognition.make();
    else if (act === "stop") void props.recognition.stop();
    else if (act === "settings") settings.open(toControl("setting-speech-model"));
  }
  return (
    <div class={styles.status} role="status">
      <Show when={props.recognition.askAt()}>
        {(at) => <p class={styles.note}>YouTube 자막은 {formatWhen(at())}에 다시 확인해요</p>}
      </Show>
      <Switch>
        <Match when={view()?.show === "absent"}>
          <StatusChip status="absent" label="음성 인식 모델이 설치되어 있지 않아요" />
        </Match>
        <Match when={download()}>
          {(found) => (
            // Each percent would be read aloud.
            <div class={styles.progress} aria-live="off">
              <Show
                when={!found().file.retrying}
                fallback={<DownloadNote size={found().size} download={found().file} />}
              >
                <Progress
                  label={
                    `음성 인식 모델 다운로드 중 · ${modelSize(found().size)}` +
                    (found().file.percent === null ? "" : ` 중 ${found().file.percent}%`)
                  }
                  value={found().file.percent}
                  labelled
                />
              </Show>
            </div>
          )}
        </Match>
        <Match when={view()?.show === "preparing"}>
          {/* As tall as the percent that follows, so that one moves nothing. */}
          <div class={styles.progress}>
            <Progress label="자막 준비 중" value={null} labelled />
          </div>
        </Match>
        <Match when={working()}>
          {(found) => (
            <div class={styles.progress} aria-live="off">
              <Progress
                label={`자막 만드는 중 · ${found().percent}%`}
                value={found().percent}
                labelled
              />
            </div>
          )}
        </Match>
        <Match when={failure()}>{(label) => <StatusChip status="failed" label={label()} />}</Match>
        <Match when={view()?.show === "silent"}>
          <StatusChip status="absent" label="말소리를 찾지 못했어요" />
        </Match>
      </Switch>
      {/* One button through every state, so it keeps the focus. */}
      <Show when={button()}>
        {(found) => (
          <Button size="sm" icon={found().icon} onClick={press}>
            {found().label}
          </Button>
        )}
      </Show>
    </div>
  );
}

/**
 * Says, under the captions' languages, that the captions are this PC's. It is there before the
 * first of them, so that one moves no row under the pointer.
 */
export function RecognitionNote(props: { recognition: PageRecognition }) {
  return (
    <Show when={props.recognition.expected()}>
      <p class={styles.source}>이 PC에서 만든 자막</p>
    </Show>
  );
}
