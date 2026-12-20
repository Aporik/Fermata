import { For, Show } from "solid-js";
import type { SummarySentence } from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { StatusChip } from "../../ui/components/status";
import { SidePanelActions } from "../../ui/layout/side-panel";
import { TimedText } from "../transcripts/rows";
import styles from "./timeline.module.css";

/** A sentence's saved rows, apart from the current source, its edits and the timeline. */
export function Evidence(props: {
  sentence: SummarySentence;
  heading: string;
  stale: boolean;
  onPlay: () => void;
  onClose: () => void;
}) {
  const unavailable = () => props.sentence.seek?.start == null;
  return (
    <div class={styles.evidence}>
      <div class={styles.evidenceHead}>
        <span class={styles.label}>{props.heading}</span>
        <Show when={props.stale}>
          <StatusChip status="unchecked" label="스크립트 변경됨" pill />
        </Show>
      </div>
      <p class={styles.claim}>{props.sentence.text}</p>
      <button type="button" class={styles.quote} disabled={unavailable()} onClick={props.onPlay}>
        <For each={props.sentence.rows}>
          {(row) => (
            <span class={styles.quoteRow}>
              <TimedText start={row.start} text={row.text} unavailable={unavailable()} />
            </span>
          )}
        </For>
      </button>
      <SidePanelActions>
        <Button
          id="timeline-evidence-close"
          variant="glass"
          size="lg"
          icon="chevronLeft"
          onClick={props.onClose}
        >
          현재 스크립트
        </Button>
      </SidePanelActions>
    </div>
  );
}
