import { flush, For, Match, Show, Switch } from "solid-js";
import type { ChannelId } from "../desktop/bindings";
import { Empty } from "../ui/components/empty";
import { Failed } from "../ui/components/failed";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import styles from "./channel-memory-tab.module.css";
import { createMemory, type Memory } from "./memory";
import { MemoryBar } from "./memory-bar";
import { MemoryList } from "./memory-list";
import { MemoryReader } from "./memory-reader";
import { PreviewBar } from "./preview-bar";
import { watchHref } from "./rows";
import type { MemorySource } from "./source";

/** Controls that the arrow keys, Space and Enter already work. */
const TYPES = "input, textarea, [role='slider'], [role='tab'], [role='radio']";
const ACTS = `${TYPES}, a, button:not([data-row])`;

/** What the channel said across its broadcasts, to search and catch up on. */
export function ChannelMemoryTab(props: { channel: ChannelId; source: MemorySource }) {
  const memory = createMemory({ channel: () => props.channel, source: () => props.source });
  let root: HTMLDivElement | undefined;

  function step(delta: number) {
    const chosen = () => root?.querySelector<HTMLElement>("[data-row][aria-current]");
    const focused = chosen()?.contains(document.activeElement);
    memory.step(delta);
    flush();
    chosen()?.scrollIntoView({ block: "nearest" });
    if (focused) chosen()?.focus({ preventScroll: true });
  }

  function press(event: KeyboardEvent) {
    const { target } = event;
    // A popover hands its keys on from outside the tab.
    if (!(target instanceof Element) || !root?.contains(target)) return;
    if (event.ctrlKey || event.altKey || event.metaKey || event.shiftKey || event.isComposing)
      return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (target.closest(TYPES)) return;
      event.preventDefault();
      step(event.key === "ArrowDown" ? 1 : -1);
      return;
    }
    if (target.closest(ACTS)) return;
    const broadcast = memory.player.broadcast();
    if (event.key === " ") {
      event.preventDefault();
      if (!event.repeat) memory.player.toggle();
    } else if (event.key === "Enter" && broadcast) {
      event.preventDefault();
      location.hash = watchHref(broadcast, memory.player.seconds());
    }
  }

  return (
    <div class={styles.tab} ref={(element) => (root = element)} tabindex="-1" onKeyDown={press}>
      <Show
        when={memory.overview.value()}
        fallback={
          <Show when={memory.overview.error()} fallback={<MemorySkeleton />}>
            {(error) => (
              <Failed
                title="기억을 불러오지 못했어요"
                error={error()}
                onRetry={memory.overview.reload}
              />
            )}
          </Show>
        }
      >
        {(overview) => (
          <>
            <MemoryBar memory={memory} overview={overview()} />
            <Show when={memory.found.error()}>
              {(error) => (
                <Failed
                  title="기억을 불러오지 못했어요"
                  error={error()}
                  onRetry={memory.found.reload}
                />
              )}
            </Show>
            <Switch>
              <Match when={memory.rows()?.length}>
                <div class={styles.panes}>
                  <MemoryList memory={memory} indexed={overview().indexed} />
                  <section class={styles.reading} aria-label="내용">
                    <MemoryReader memory={memory} />
                    <PreviewBar memory={memory} />
                  </section>
                </div>
              </Match>
              <Match when={memory.rows() && !(overview().indexing.running && !overview().indexed)}>
                <Nothing memory={memory} indexed={overview().indexed} />
              </Match>
              <Match when={!memory.found.error()}>
                <PanesSkeleton />
              </Match>
            </Switch>
          </>
        )}
      </Show>
    </div>
  );
}

function Nothing(props: { memory: Memory; indexed: number }) {
  return (
    <Show
      when={props.indexed > 0}
      fallback={
        <Empty icon="talk" title="아직 읽을 방송이 없어요">
          방송에 스크립트나 자막이 있으면 여기에서 찾을 수 있어요.
        </Empty>
      }
    >
      <Switch>
        <Match when={props.memory.searching()}>
          <Empty icon="search" title="찾은 말이 없어요" />
        </Match>
        <Match when={props.memory.browse() === "qa"}>
          <Empty icon="talk" title="찾은 질문·답변이 없어요" />
        </Match>
        <Match when={props.memory.browse() === "song_talk"}>
          <Empty icon="talk" title="찾은 노래 곁의 말이 없어요" />
        </Match>
        <Match when={props.memory.browse() === "announcements"}>
          <Empty icon="talk" title="찾은 공지가 없어요" />
        </Match>
        <Match when={props.memory.browse() === "terms"}>
          <Empty icon="talk" title="자주 나온 말이 없어요" />
        </Match>
        <Match when={props.memory.browse() === "streams"}>
          <Empty icon="talk" title="조건에 맞는 방송이 없어요" />
        </Match>
      </Switch>
    </Show>
  );
}

/** Holds the place of the tab while the channel is read. */
export function MemorySkeleton() {
  return (
    <div class={styles.tab} role="status" aria-label="기억 불러오는 중">
      <div class={[styles.field, skeleton.place]} />
      <PanesSkeleton />
    </div>
  );
}

const widths = ["72%", "56%", "64%", "48%", "68%"];

function PanesSkeleton() {
  return (
    <div class={[styles.panes, skeleton.place]} aria-hidden="true">
      <div class={styles.waiting}>
        <For each={widths}>{(width) => <Bar width={width} />}</For>
      </div>
      <div class={styles.waiting}>
        <For each={widths.toReversed()}>{(width) => <Bar width={width} />}</For>
      </div>
    </div>
  );
}
