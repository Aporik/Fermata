import { createEffect, createMemo, createSignal } from "solid-js";
import type {
  ChannelId,
  MemoryRagCitation,
  MemoryRagOutcome,
  RagBullet,
  SearchFilter,
} from "../desktop/bindings";
import { apiProblems } from "../downloads/api-problems";
import { same } from "./latest";
import type { Found } from "./rows";
import type { MemorySource } from "./source";

/** The summary of what a search found. */
export type RagState =
  | { kind: "idle" }
  | { kind: "loading" }
  /** Without bullets, nothing that was found answers the search. */
  | { kind: "done"; bullets: RagBullet[]; citations: MemoryRagCitation[]; estimated: boolean }
  /** What the person can fix. */
  | { kind: "problem"; message: string; retryable: boolean }
  | { kind: "error"; error: unknown };

interface Search {
  channel: ChannelId;
  query: string;
  filter: SearchFilter;
}

function stateOf(outcome: MemoryRagOutcome): RagState {
  switch (outcome.status) {
    case "done": {
      const { bullets, citations, estimated } = outcome;
      return { kind: "done", bullets, citations, estimated };
    }
    case "cancelled":
      return { kind: "idle" };
    case "lowVram":
      return {
        kind: "problem",
        message: "비디오 메모리가 부족해요. 다른 프로그램을 닫고 다시 시도하세요.",
        retryable: true,
      };
    case "unavailable":
      return {
        kind: "problem",
        message: "설정에서 요약 모델이나 API 연결을 확인하세요.",
        retryable: false,
      };
    case "apiError":
      return { kind: "problem", message: apiProblems[outcome.problem], retryable: true };
    default: {
      const _exhaustive: never = outcome;
      return _exhaustive;
    }
  }
}

/** Sums up what `search` found when the person asks, and opens the talk that it cites. */
export function createSummary(options: {
  search: () => Search | undefined;
  found: { value: () => Found | undefined; fresh: () => boolean };
  canSummarize: () => boolean;
  source: () => Pick<MemorySource, "summarizeSearch" | "cancelRag">;
  /** The model that could sum up is gone. */
  onUnavailable: () => void;
}) {
  const { found, canSummarize, source, onUnavailable } = options;
  /** A new object for each search, so a summary shows only for the one that it was asked for. */
  const search = createMemo(() => options.search(), { equals: same });
  const [last, setLast] = createSignal<{ search: Search; state: RagState } | undefined>(undefined);
  const state = createMemo((): RagState => {
    const now = last();
    return now && now.search === search() ? now.state : { kind: "idle" };
  });
  const offered = createMemo(() => {
    const value = found.value();
    return (
      search() !== undefined &&
      canSummarize() &&
      value?.kind === "search" &&
      value.results.hits.length > 0
    );
  });
  /** What shows can also be of the search before. */
  const canAsk = () => offered() && found.fresh();

  const [chosen, setChosen] = createSignal<number | undefined>(undefined);
  const [reveal, setReveal] = createSignal(0);
  const citation = createMemo(() => {
    const [now, n] = [state(), chosen()];
    return now.kind === "done" ? now.citations.find((one) => one.n === n) : undefined;
  });

  /** Counts summaries, so one that something newer overtook does nothing. */
  let turn = 0;
  let running: { from: Pick<MemorySource, "cancelRag">; channel: ChannelId } | undefined;
  function stop() {
    turn++;
    // It has nothing left to stop when this fails.
    running?.from.cancelRag(running.channel).catch(() => {});
    running = undefined;
  }
  createEffect(
    () => search(),
    () => stop,
  );
  function close() {
    setLast(undefined);
    setChosen(undefined);
  }

  async function ask() {
    const asked = search();
    if (!asked || !canAsk()) return;
    const from = source();
    const mine = ++turn;
    running = { from, channel: asked.channel };
    setChosen(undefined);
    setLast({ search: asked, state: { kind: "loading" } });
    let next: RagState;
    let gone = false;
    try {
      const outcome = await from.summarizeSearch(asked.channel, asked.query, asked.filter);
      gone = outcome.status === "unavailable";
      next = stateOf(outcome);
    } catch (error) {
      next = { kind: "error", error };
    }
    if (mine !== turn) return;
    running = undefined;
    setLast({ search: asked, state: next });
    if (gone) onUnavailable();
  }

  return {
    state,
    /** The search has something to sum up, and a model that can. */
    offered,
    /** The same, once what was found is of the search that is typed now. */
    canAsk,
    ask,
    cancel: () => {
      stop();
      close();
    },
    close,
    /** The passage that the person opened from the summary that shows. */
    citation,
    /** Its number. */
    cited: () => citation()?.n,
    /** Changes each time a passage is opened, also when it already was. */
    reveal,
    open(cite: MemoryRagCitation) {
      setChosen(cite.n);
      setReveal((count) => count + 1);
    },
    clearCitation: () => setChosen(undefined),
  };
}
