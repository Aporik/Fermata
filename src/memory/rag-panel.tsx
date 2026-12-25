import type { JSX } from "@solidjs/web";
import { For, Match, Show, Switch } from "solid-js";
import type { MemoryRagCitation } from "../desktop/bindings";
import { Button, IconButton } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import type { Memory } from "./memory";
import styles from "./rag-panel.module.css";
import { dayOf } from "./rows";
import type { RagState } from "./summary";

/** What the search found, summed up. Each claim leads to the talk that it cites. */
export function RagPanel(props: { memory: Memory }) {
  const only = <K extends RagState["kind"]>(kind: K) => {
    const state = props.memory.summary.state();
    return isKind(state, kind) ? state : undefined;
  };
  return (
    <section class={styles.panel} aria-label="근거 정리">
      <header class={styles.head}>
        <h2 class={styles.title}>근거 정리</h2>
        <Show when={only("done")?.estimated}>
          <span class={styles.meta}>추정 · 원문 확인</span>
        </Show>
        <div class={styles.action}>
          <Show
            when={only("loading")}
            fallback={
              <IconButton
                icon="close"
                label="닫기"
                size="sm"
                onClick={props.memory.summary.close}
              />
            }
          >
            <Button size="sm" variant="ghost" onClick={props.memory.summary.cancel}>
              취소
            </Button>
          </Show>
        </div>
      </header>
      <Switch>
        <Match when={only("loading")}>
          <p class={styles.meta} role="status">
            근거를 정리하는 중...
          </p>
          <div class={skeleton.place} aria-hidden="true">
            <Bar width="88%" />
            <Bar width="64%" />
          </div>
        </Match>
        <Match when={only("problem")}>
          {(state) => (
            <Failure memory={props.memory} retryable={state().retryable}>
              {state().message}
            </Failure>
          )}
        </Match>
        <Match when={only("error")}>
          {(state) => (
            <Failure memory={props.memory} retryable>
              <ErrorText error={state().error} />
            </Failure>
          )}
        </Match>
        <Match when={only("done")}>
          {(state) => <Answer memory={props.memory} answer={state()} />}
        </Match>
      </Switch>
    </section>
  );
}

function isKind<K extends RagState["kind"]>(
  state: RagState,
  kind: K,
): state is Extract<RagState, { kind: K }> {
  return state.kind === kind;
}

function Failure(props: { memory: Memory; retryable: boolean; children: JSX.Element }) {
  return (
    <div class={styles.failure}>
      <p>근거를 정리하지 못했어요. {props.children}</p>
      <Show when={props.retryable && props.memory.summary.canAsk()}>
        <Button size="sm" onClick={() => void props.memory.summary.ask()}>
          다시 시도
        </Button>
      </Show>
    </div>
  );
}

function Answer(props: { memory: Memory; answer: Extract<RagState, { kind: "done" }> }) {
  const cited = (cites: number[]) =>
    props.answer.citations.filter((citation) => cites.includes(citation.n));
  return (
    <Show
      when={props.answer.bullets.length}
      fallback={<p class={styles.note}>분석된 방송에서 관련 근거를 찾지 못했어요.</p>}
    >
      <ul class={styles.claims}>
        <For each={props.answer.bullets}>
          {(bullet) => (
            <li>
              {bullet.claim}{" "}
              <For each={cited(bullet.cites)}>
                {(citation) => <Cite memory={props.memory} citation={citation} />}
              </For>
            </li>
          )}
        </For>
      </ul>
    </Show>
  );
}

function Cite(props: { memory: Memory; citation: MemoryRagCitation }) {
  const source = () => {
    const { date, startS, title } = props.citation;
    return `${dayOf(date)} · ${formatClock(startS ?? 0)} · ${title}`;
  };
  return (
    <Tooltip
      label={source()}
      type="button"
      class={styles.cite}
      aria-pressed={props.memory.summary.cited() === props.citation.n ? "true" : "false"}
      onClick={() => props.memory.openCitation(props.citation)}
    >
      [{props.citation.n}]
    </Tooltip>
  );
}
