import { For, Show } from "solid-js";
import type { Overview as OverviewDto, Topic, TranscriptJob } from "../../desktop/bindings";
import { generationProgress } from "../../downloads/transcripts";
import { Button, IconButton } from "../../ui/components/button";
import { StatusChip } from "../../ui/components/status";
import type { Talk } from "./talk";
import styles from "./timeline.module.css";

/**
 * `한눈에` with the saved overview and its topics, else the next run the timeline waits for:
 * the transcript, then the summary.
 */
export function Overview(props: {
  talk: Talk;
  /** A transcription of the item that has not ended. */
  transcribing: TranscriptJob | undefined;
  /** The topic whose segments a click steps through. */
  topic: string | undefined;
  onTopic: (topic: Topic) => void;
}) {
  const view = () => props.talk.view();
  const busy = () => props.talk.starting() || props.talk.active() !== undefined;
  return (
    <Show
      when={view()?.overview}
      fallback={
        <Show when={props.transcribing ?? props.talk.active()}>
          {(job) => <div class={styles.prompt}>{generationProgress(job())}</div>}
        </Show>
      }
    >
      {(overview) => (
        <section id="timeline-overview" class={styles.overview} aria-label="한눈에">
          <div class={styles.overviewHead}>
            <h2 class={styles.label}>한눈에</h2>
            <Show when={view()?.stale}>
              <StatusChip status="unchecked" label="스크립트 변경됨" pill />
            </Show>
            <Show when={props.talk.runnable()}>
              <IconButton
                icon={busy() ? "loading" : "refresh"}
                label="요약 다시 생성"
                size="sm"
                disabled={busy() || !view()?.playable}
                onClick={() => void props.talk.generate()}
              />
            </Show>
          </div>
          <Show when={props.talk.active()}>
            {(job) => <div class={styles.running}>{generationProgress(job())}</div>}
          </Show>
          <p class={styles.summary}>{sentences(overview())}</p>
          <div class={styles.topics} role="group" aria-label="주제">
            <For each={overview().topics} keyed={false}>
              {(topic) => (
                <button
                  type="button"
                  class={styles.topic}
                  aria-pressed={props.topic === topic().label ? "true" : "false"}
                  onClick={() => props.onTopic(topic())}
                >
                  {topic().label}
                </button>
              )}
            </For>
          </div>
        </section>
      )}
    </Show>
  );
}

/** Starts what the timeline lacks: the transcript, then the summary. */
export function Generate(props: {
  talk: Talk;
  /** The page plays saved media without a transcript, which `스크립트 생성` makes. */
  canTranscribe: boolean;
  onTranscribe: () => void;
}) {
  return (
    <Show
      when={props.canTranscribe}
      fallback={
        <Show when={props.talk.runnable() && props.talk.view() && !props.talk.view()?.overview}>
          <Button
            variant="glass"
            size="lg"
            icon="write"
            disabled={
              !props.talk.view()?.playable ||
              props.talk.starting() ||
              props.talk.active() !== undefined
            }
            onClick={() => void props.talk.generate()}
          >
            요약 생성
          </Button>
        </Show>
      }
    >
      <Button variant="glass" size="lg" icon="captions" onClick={() => props.onTranscribe()}>
        스크립트 생성
      </Button>
    </Show>
  );
}

const sentences = (overview: OverviewDto) => overview.sentences.join(" ");
