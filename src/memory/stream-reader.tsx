import { createSignal, flush, For, Match, Show, Switch } from "solid-js";
import type {
  ItemMemoryDetail,
  MemorySegment,
  MemorySong,
  MemoryStream,
  MemoryTopic,
  ReadAloudMatch,
} from "../desktop/bindings";
import { Failed } from "../ui/components/failed";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { formatClock } from "../ui/format";
import { createKept } from "../ui/layout/kept-scroll";
import { Choices } from "./choices";
import { createLatest } from "./latest";
import type { Memory } from "./memory";
import { ReaderHead, WatchLink } from "./memory-reader";
import styles from "./memory-reader.module.css";
import { dayOf, highlightsOf, type Pane, panesOf, watchHref } from "./rows";
import { SaidText } from "./said";

/** One broadcast to catch up on: what it was about, what chat it read, and what was sung. */
export function StreamReader(props: { memory: Memory; stream: MemoryStream }) {
  const [pane, setPane] = createKept<Pane>("memory pane", "gist");
  const read = createLatest(
    () => ({ item: props.stream.item, revision: props.memory.revision() }),
    ({ item }) => props.memory.source().detail(item),
    (answered, asked) => answered.item === asked.item,
  );
  /** The chosen pane, where this broadcast has it. */
  const shown = (detail: ItemMemoryDetail) =>
    panesOf(detail).find(({ value }) => value === pane())?.value ?? "gist";
  const facts = () => {
    const { date, durationSeconds } = props.stream;
    return [dayOf(date), ...(durationSeconds === null ? [] : [formatClock(durationSeconds)])];
  };
  return (
    <>
      <ReaderHead
        title={props.stream.title}
        facts={facts()}
        action={<WatchLink href={watchHref(props.stream)} />}
      />
      <Show
        when={read.value()}
        fallback={
          <Show when={read.error()} fallback={<Waiting />}>
            {(error) => (
              <Failed title="방송을 불러오지 못했어요" error={error()} onRetry={read.reload} />
            )}
          </Show>
        }
      >
        {(detail) => (
          <>
            <Show when={panesOf(detail()).length > 1}>
              <Choices
                label="방송 내용"
                value={shown(detail())}
                options={panesOf(detail())}
                onChange={setPane}
              />
            </Show>
            <Switch fallback={<Gist memory={props.memory} detail={detail()} />}>
              <Match when={shown(detail()) === "chat"}>
                <ReadAloudList memory={props.memory} messages={detail().readAloud} />
              </Match>
              <Match when={shown(detail()) === "songs"}>
                <Songs memory={props.memory} songs={detail().songs} />
              </Match>
            </Switch>
          </>
        )}
      </Show>
    </>
  );
}

function Waiting() {
  return (
    <div class={[styles.waiting, skeleton.place]} role="status" aria-label="방송 불러오는 중">
      <Bar width="88%" />
      <Bar width="72%" />
      <Bar width="80%" />
    </div>
  );
}

function Gist(props: { memory: Memory; detail: ItemMemoryDetail }) {
  let segments: HTMLElement | undefined;
  /** The topic whose segments are marked. */
  const [topic, setTopic] = createSignal<MemoryTopic>();
  const summarized = () => props.detail.overview.length > 0 || props.detail.segments.length > 0;
  const highlights = () => highlightsOf(props.detail.moments);
  function open(next: MemoryTopic) {
    setTopic(next);
    const first = props.detail.segments.find(({ id }) => next.segments.includes(id));
    if (!first) return;
    props.memory.player.seek(first.startS ?? 0);
    flush();
    const target = segments?.querySelector(`[data-segment="${first.id}"]`);
    const reader = target?.closest("[data-reader]");
    if (target && reader)
      reader.scrollTop += target.getBoundingClientRect().top - reader.getBoundingClientRect().top;
  }
  return (
    <div class={styles.gist}>
      <Show when={props.detail.overview.length}>
        <p class={styles.overview}>{props.detail.overview.join(" ")}</p>
      </Show>
      <Show when={props.detail.topics.length}>
        <div class={styles.topics} role="group" aria-label="주제">
          <For each={props.detail.topics}>
            {(entry) => (
              <button
                type="button"
                class={styles.topic}
                aria-pressed={topic() === entry ? "true" : "false"}
                onClick={() => open(entry)}
              >
                {entry.label}
              </button>
            )}
          </For>
        </div>
      </Show>
      <Show when={highlights().length}>
        <section aria-label="주요 순간">
          <h3 class={styles.label}>주요 순간</h3>
          <ol class={styles.script}>
            <For each={highlights()}>
              {(highlight) => (
                <li>
                  <button
                    type="button"
                    class={styles.line}
                    onClick={() => props.memory.player.seek(highlight.at)}
                  >
                    <span class={styles.time}>{formatClock(highlight.at)}</span>
                    <span class={styles.moment}>
                      <Show when={highlight.about}>
                        {(about) => (
                          <span class={styles.about} lang={about().lang}>
                            {about().text}
                          </span>
                        )}
                      </Show>
                      <Show when={highlight.said}>
                        {(said) => <SaidText said={said()} original={props.memory.original()} />}
                      </Show>
                      <span class={styles.meta}>{highlight.label}</span>
                    </span>
                  </button>
                </li>
              )}
            </For>
          </ol>
        </section>
      </Show>
      <Show when={props.detail.segments.length}>
        <section aria-label="내용" ref={(element) => (segments = element)}>
          <For each={props.detail.segments}>
            {(segment) => (
              <Segment
                segment={segment}
                marked={!!topic()?.segments.includes(segment.id)}
                onPlay={(seconds) => props.memory.player.playFrom(seconds)}
              />
            )}
          </For>
        </section>
      </Show>
      <Show when={!summarized()}>
        <Show when={props.detail.terms.length}>
          <section aria-label="자주 나온 말">
            <h3 class={styles.label}>자주 나온 말</h3>
            <div class={styles.topics} lang="ja">
              <For each={props.detail.terms}>
                {(term) => (
                  <button
                    type="button"
                    class={styles.topic}
                    onClick={() => props.memory.player.seek(term.firstS ?? 0)}
                  >
                    {term.term}
                  </button>
                )}
              </For>
            </div>
          </section>
        </Show>
        <div class={styles.unsummarized}>
          <Show when={!highlights().length}>
            <p class={styles.meta}>정리된 핵심 장면이 없어요.</p>
          </Show>
          <Show when={props.detail.hasMedia}>
            <a class={styles.link} href={`#play/${props.detail.item}/overview`}>
              요약 보기
            </a>
          </Show>
        </div>
      </Show>
    </div>
  );
}

function Segment(props: {
  segment: MemorySegment;
  /** It belongs to the chosen topic. */
  marked: boolean;
  onPlay: (seconds: number) => void;
}) {
  return (
    <div
      class={styles.segment}
      data-segment={props.segment.id}
      data-marked={props.marked ? "" : undefined}
    >
      <button
        type="button"
        class={styles.heading}
        onClick={() => props.onPlay(props.segment.startS ?? 0)}
      >
        <span class={styles.time}>{formatClock(props.segment.startS ?? 0)}</span>
        {props.segment.heading}
      </button>
      <ul>
        <For each={props.segment.sentences}>
          {(sentence) => (
            <li>
              <button
                type="button"
                class={styles.sentence}
                onClick={() => props.onPlay(sentence.startS ?? 0)}
              >
                {sentence.text}
              </button>
            </li>
          )}
        </For>
      </ul>
    </div>
  );
}

const marksOf = ({ paid, isQuestion }: ReadAloudMatch) =>
  [paid && "후원", isQuestion && "질문"].filter(Boolean).join(" · ");

/** The chat that was read aloud. The time is when it was read. */
function ReadAloudList(props: { memory: Memory; messages: ReadAloudMatch[] }) {
  return (
    <ol class={styles.script}>
      <For each={props.messages}>
        {(message) => (
          <li>
            <button
              type="button"
              class={styles.line}
              onClick={() => props.memory.player.seek(message.spokenTS ?? 0)}
            >
              <span class={styles.time}>{formatClock(message.spokenTS ?? 0)}</span>
              <span class={styles.moment}>
                <span lang="ja">{message.chatText}</span>
                <Show when={marksOf(message)}>
                  {(marks) => <span class={styles.meta}>{marks()}</span>}
                </Show>
              </span>
            </button>
          </li>
        )}
      </For>
    </ol>
  );
}

function Songs(props: { memory: Memory; songs: MemorySong[] }) {
  return (
    <ol class={styles.script}>
      <For each={props.songs}>
        {(song) => (
          <li>
            <button
              type="button"
              class={styles.line}
              onClick={() => props.memory.player.playFrom(song.startS ?? 0)}
            >
              <span class={styles.time}>{formatClock(song.startS ?? 0)}</span>
              <span class={styles.moment}>
                <span>{song.title}</span>
                <Show when={song.artist}>
                  <span class={styles.meta}>{song.artist}</span>
                </Show>
              </span>
            </button>
          </li>
        )}
      </For>
    </ol>
  );
}
