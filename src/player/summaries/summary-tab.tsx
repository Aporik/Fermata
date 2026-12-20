import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, For, onSettled, Show, useContext } from "solid-js";
import type { ItemId, SummaryClaim, SummaryJob, SummaryView } from "../../desktop/bindings";
import { generationProgress, Transcripts as Jobs } from "../../downloads/transcripts";
import { Button, IconButton } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import { StatusChip } from "../../ui/components/status";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { focusNext } from "../setlists/focus-next";
import { matches, queryWords } from "../transcripts/find";
import { Finder, TimedText } from "../transcripts/transcript-tab";
import styles from "../transcripts/transcript-tab.module.css";

export function SummaryTab(props: {
  item: ItemId;
  view: SummaryView;
  reload: () => Promise<void>;
  onOpen: (claim: SummaryClaim) => void;
}) {
  const jobs = useContext(Jobs);
  const [job, setJob] = createSignal<SummaryJob>();
  const [starting, setStarting] = createSignal(false);
  const [finding, setFinding] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [step, setStep] = createSignal(0);
  const [list, setList] = createSignal<HTMLElement>();
  const saved = () => props.view.claims.length > 0;
  const active = () => {
    const current = job();
    return current && !["done", "failed", "cancelled"].includes(current.stage.state)
      ? current
      : undefined;
  };
  let request = 0;
  /** Until the request returns, the listed job is still the previous run's. */
  let launching = false;
  /** The next look reads the run this tab just started, which may have failed already. */
  let launched = false;

  async function poll() {
    if (!jobs || launching) return;
    const asked = ++request;
    const fresh = launched;
    launched = false;
    try {
      const found = (await jobs.summaryJobs()).find((row) => row.item === props.item);
      if (asked !== request) return;
      const state = found?.stage.state;
      if (state === "failed" && (active() || fresh)) toast.error("요약을 만들지 못했어요.");
      if (state === "done" && job()?.stage.state !== "done") void props.reload();
      setJob(found);
    } catch {
      // The next poll tries again.
    }
  }

  onSettled(() => {
    void poll();
    const timer = setInterval(() => void poll(), 1000);
    return () => {
      request += 1;
      clearInterval(timer);
    };
  });

  async function generate() {
    if (!jobs || starting() || active()) return;
    setStarting(true);
    launching = true;
    request += 1;
    try {
      await jobs.summarize(props.item, saved());
      launching = false;
      launched = true;
      setJob(undefined);
      await poll();
    } catch {
      toast.error("요약 생성을 시작하지 못했어요.");
      await props.reload();
    } finally {
      launching = false;
      setStarting(false);
    }
  }

  const results = createMemo(() => {
    const words = queryWords(query());
    return props.view.claims.flatMap((claim) => {
      const marks = matches(claim.text, words);
      return marks ? [{ claim, marks }] : [];
    });
  });
  const marked = createMemo(() => new Map(results().map(({ claim, marks }) => [claim, marks])));
  const index = () => Math.min(step(), Math.max(0, results().length - 1));
  const current = createMemo(() => results()[index()]?.claim);
  createEffect(
    () => ({ claim: current(), element: list() }),
    ({ claim, element }) => {
      if (claim) element?.querySelector("[data-found]")?.scrollIntoView({ block: "center" });
    },
  );

  return (
    <SidePanelTab value="summary" ref={setList}>
      <Show
        when={saved()}
        fallback={
          <Empty
            icon="fileText"
            title="요약이 없어요"
            action={
              <Show
                when={active()}
                fallback={
                  <Button
                    variant="primary"
                    disabled={!jobs || starting()}
                    onClick={() => void generate()}
                  >
                    요약 생성
                  </Button>
                }
              >
                {(run) => <div class={styles.progress}>{generationProgress(run())}</div>}
              </Show>
            }
          >
            주요 내용을 읽고 원문을 확인할 수 있어요.
          </Empty>
        }
      >
        <Show when={props.view.stale}>
          <StatusChip status="unchecked" label="스크립트 변경됨" pill />
        </Show>
        <ol class={styles.lines}>
          <For each={props.view.claims} keyed={false}>
            {(claim) => (
              <li>
                <button
                  class={styles.line}
                  type="button"
                  data-found={current() === claim() ? "" : undefined}
                  onClick={() => props.onOpen(claim())}
                >
                  <TimedText
                    start={claim().start}
                    text={claim().text}
                    marks={marked().get(claim())}
                    unavailable={claim().seek?.start == null}
                  />
                  <Icon name="chevronRight" size={14} />
                </button>
              </li>
            )}
          </For>
        </ol>
        <SidePanelActions wide={finding()}>
          <Show
            when={finding()}
            fallback={
              <>
                <IconButton
                  icon="search"
                  label="찾기"
                  id="summary-find"
                  size="lg"
                  variant="glass"
                  onClick={() => {
                    setFinding(true);
                    focusNext("#summary-query input");
                  }}
                />
                <Button
                  variant="glass"
                  size="lg"
                  icon={starting() || active() ? "loading" : "refresh"}
                  disabled={!jobs || !props.view.playable || starting() || !!active()}
                  onClick={() => void generate()}
                >
                  다시 생성
                </Button>
              </>
            }
          >
            <Finder
              id="summary-query"
              label="요약에서 찾기"
              query={query()}
              count={results().length}
              step={index()}
              onQuery={(value) => {
                setQuery(value);
                setStep(0);
              }}
              onStep={(by) => {
                const count = results().length;
                if (count) setStep((index() + by + count) % count);
              }}
              onClose={() => {
                setFinding(false);
                setQuery("");
                focusNext("#summary-find");
              }}
            />
          </Show>
        </SidePanelActions>
      </Show>
    </SidePanelTab>
  );
}
