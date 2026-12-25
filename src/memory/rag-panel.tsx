import { For, Match, Show, Switch } from "solid-js";
import type { MemoryRagAnswer, MemoryRagCitation } from "../desktop/bindings";
import { Button, IconButton } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import type { Memory, RagState } from "./memory";
import styles from "./rag-panel.module.css";
import { dayOf } from "./rows";

/** What the search found, summed up. Each claim leads to the talk that it cites. */
export function RagPanel(props: { memory: Memory }) {
  const only = <K extends RagState["kind"]>(kind: K) => {
    const state = props.memory.rag();
    return isKind(state, kind) ? state : undefined;
  };
  return (
    <section class={styles.panel} aria-label="근거 정리">
      <header class={styles.head}>
        <h2 class={styles.title}>근거 정리</h2>
        <Show when={only("done")?.answer.estimated}>
          <span class={styles.meta}>추정 · 원문 확인</span>
        </Show>
        <div class={styles.action}>
          <Show
            when={only("loading")}
            fallback={
              <IconButton icon="close" label="닫기" size="sm" onClick={props.memory.closeRag} />
            }
          >
            <Button size="sm" variant="ghost" onClick={props.memory.cancelRag}>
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
        <Match when={only("error")}>
          {(state) => (
            <div class={styles.failure}>
              <p>
                근거를 정리하지 못했어요. <ErrorText error={state().error} />
              </p>
              <Button size="sm" onClick={() => void props.memory.summarizeSearch()}>
                다시 시도
              </Button>
            </div>
          )}
        </Match>
        <Match when={only("done")}>
          {(state) => <Answer memory={props.memory} answer={state().answer} />}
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

function Answer(props: { memory: Memory; answer: MemoryRagAnswer }) {
  const cited = (cites: number[]) =>
    props.answer.citations.filter((citation) => cites.includes(citation.n));
  return (
    <Show
      when={props.answer.hasEvidence && props.answer.bullets.length}
      fallback={
        <p class={styles.note}>
          {props.answer.note || "분석된 방송에서 관련 근거를 찾지 못했어요."}
        </p>
      }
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
      aria-pressed={props.memory.cited() === props.citation.n ? "true" : "false"}
      onClick={() => props.memory.openCitation(props.citation)}
    >
      [{props.citation.n}]
    </Tooltip>
  );
}
