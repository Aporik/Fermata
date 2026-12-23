import { createConfirm } from "@ui-sdk/solid/alert-dialog";
import { onSettled } from "solid-js";
import { ConfirmDialog, type Question } from "../ui/components/dialog";
import type { RunningWorkDto } from "./bindings";

/** Apart from the shared `confirm`, whose open question a quit from the tray must not answer. */
const confirmQuit = createConfirm<Question>();

function stops(work: RunningWorkDto): string[] {
  return [
    ...work.recordings.map((title) => `${title} · 녹화 중`),
    ...(work.saves > 0 ? [`다운로드 중인 영상 ${work.saves}개`] : []),
    ...(work.importing ? ["파일 가져오는 중"] : []),
  ];
}

/** Asks before a quit from the tray stops work that runs. */
export function QuitDialog(props: {
  subscribe: (listener: (work: RunningWorkDto) => void) => Promise<void>;
  quit: () => Promise<void>;
}) {
  let open: AbortController | undefined;
  async function ask(work: RunningWorkDto) {
    // A newer request knows what runs now, so it takes the place of the open question.
    open?.abort();
    open = new AbortController();
    const { signal } = open;
    // Only the fullscreen element shows while there is one.
    if (document.fullscreenElement) await document.exitFullscreen();
    const agreed = await confirmQuit(
      {
        title: "진행 중인 작업이 있어요",
        items: stops(work),
        confirmLabel: "작업을 중지하고 종료",
        danger: true,
      },
      { signal },
    );
    if (agreed) await props.quit();
  }
  onSettled(() => {
    void props.subscribe((work) => void ask(work));
  });
  return <ConfirmDialog asker={confirmQuit} />;
}
