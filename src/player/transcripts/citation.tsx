import { For, Show } from "solid-js";
import type { SummaryClaim } from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { StatusChip } from "../../ui/components/status";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { TimedText } from "./transcript-tab";
import styles from "./transcript-tab.module.css";

/** A visit to the saved rows, independent of any current source, edits or selection. */
export function Citation(props: {
  claim: SummaryClaim;
  stale: boolean;
  hasTranscript: boolean;
  onPlay: () => void;
  onClose: () => void;
}) {
  const unavailable = () => props.claim.seek?.start == null;
  return (
    <SidePanelTab value="transcript">
      <Show when={props.stale}>
        <StatusChip status="unchecked" label="스크립트 변경됨" pill />
      </Show>
      <p class={styles.claim}>{props.claim.text}</p>
      <button type="button" class={styles.quote} disabled={unavailable()} onClick={props.onPlay}>
        <For each={props.claim.rows}>
          {(row) => (
            <span class={styles.line}>
              <TimedText start={row.start} text={row.text} unavailable={unavailable()} />
            </span>
          )}
        </For>
      </button>
      <SidePanelActions>
        <Button
          variant="glass"
          size="lg"
          icon={props.hasTranscript ? "captions" : "chevronLeft"}
          onClick={props.onClose}
        >
          {props.hasTranscript ? "현재 스크립트" : "요약으로"}
        </Button>
      </SidePanelActions>
    </SidePanelTab>
  );
}
