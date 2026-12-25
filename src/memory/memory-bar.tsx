import { Show } from "solid-js";
import type { ChannelMemoryOverview } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { SearchField } from "../ui/components/field";
import { Choices } from "./choices";
import { Coverage } from "./coverage";
import { PeriodFilterButton, SongFilterButton } from "./filters";
import type { Memory } from "./memory";
import styles from "./memory-bar.module.css";
import { browsesOf, scopesOf } from "./rows";

/** Asks for the summary, or puts away the one that shows or is being written. */
function pressSummary({ summary }: Memory) {
  const { kind } = summary.state();
  switch (kind) {
    case "idle":
    case "error":
      return void summary.ask();
    case "loading":
      return summary.cancel();
    case "done":
    case "problem":
      return summary.close();
    default: {
      const _exhaustive: never = kind;
      return _exhaustive;
    }
  }
}

/** The search, how much of the channel it covers, and what narrows it. */
export function MemoryBar(props: { memory: Memory; overview: ChannelMemoryOverview }) {
  return (
    <div class={styles.bar}>
      <div class={styles.line}>
        <div class={styles.search}>
          <SearchField
            label="기억 검색"
            placeholder="기억나는 말이나 궁금한 주제를 입력하세요"
            value={props.memory.typed()}
            onInput={(text) => props.memory.type(text)}
            onSubmit={() => props.memory.search(props.memory.typed())}
            onEscape={() => props.memory.search("")}
          />
        </div>
        <Coverage memory={props.memory} overview={props.overview} />
      </div>
      <div class={styles.line}>
        <Show
          when={props.memory.searching()}
          fallback={
            <Choices
              label="보기"
              value={props.memory.browse()}
              options={browsesOf(props.overview)}
              onChange={(browse) => props.memory.setBrowse(browse)}
            />
          }
        >
          <div class={styles.group}>
            <Choices
              label="검색 범위"
              value={props.memory.scope()}
              options={scopesOf(props.overview)}
              onChange={props.memory.setScope}
            />
            <Button
              size="sm"
              variant={props.memory.spread() ? "secondary" : "ghost"}
              aria-pressed={props.memory.spread() ? "true" : "false"}
              onClick={() => props.memory.setSpread(!props.memory.spread())}
            >
              분포
            </Button>
            <Show when={props.memory.summary.offered()}>
              <Button
                size="sm"
                variant={props.memory.summary.state().kind === "idle" ? "ghost" : "secondary"}
                aria-pressed={props.memory.summary.state().kind === "idle" ? "false" : "true"}
                disabled={
                  props.memory.summary.state().kind === "idle" && !props.memory.summary.canAsk()
                }
                onClick={() => pressSummary(props.memory)}
              >
                근거 정리
              </Button>
            </Show>
          </div>
        </Show>
        <div class={styles.group}>
          <SongFilterButton memory={props.memory} songs={props.overview.availableSongs} />
          <PeriodFilterButton memory={props.memory} months={props.overview.availableMonths} />
        </div>
      </div>
    </div>
  );
}
