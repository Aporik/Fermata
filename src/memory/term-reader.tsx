import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { ChannelTerm, MemoryTermAppearance } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Failed } from "../ui/components/failed";
import { formatClock, formatWhole } from "../ui/format";
import { createLatest } from "./latest";
import type { Memory } from "./memory";
import { ReaderHead, WatchLink } from "./memory-reader";
import styles from "./memory-reader.module.css";
import { dayOf, sceneAround, songBeside, watchHref } from "./rows";
import { SaidText } from "./said";
import { Script } from "./script";

const keyOf = ({ item, lineIdx }: MemoryTermAppearance) => `${item} ${lineIdx}`;

/** Every time the channel said a word, oldest first. A click opens the script around one. */
export function TermReader(props: { memory: Memory; term: ChannelTerm }) {
  const [opened, setOpened] = createSignal<string>();
  const asked = createMemo(() => ({ term: props.term.term, filter: props.memory.filter() }), {
    equals: (a, b) => JSON.stringify(a) === JSON.stringify(b),
  });
  const read = createLatest(asked, async ({ term, filter }) => ({
    term,
    rows: await props.memory.source().termAppearances(props.memory.channel(), term, filter),
  }));
  const found = () => {
    const value = read.value();
    return value?.term === props.term.term ? value.rows : undefined;
  };
  createEffect(
    () => ({ player: props.memory.player, first: found()?.[0] }),
    ({ player, first }) => first && player.cue({ broadcast: first, at: first.line.startS ?? 0 }),
  );
  const facts = () => {
    const rows = found();
    // The counts of the list are of the whole channel.
    if (props.memory.period() === "all" && props.memory.song() === null)
      return [`${formatWhole(props.term.streams)}개 방송`, `${formatWhole(props.term.count)}회`];
    return rows ? [`${new Set(rows.map(({ item }) => item)).size}개 방송`] : [];
  };
  return (
    <>
      <ReaderHead
        title={props.term.term}
        spoken
        facts={facts()}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon="search"
            onClick={() => props.memory.search(props.term.term)}
          >
            검색으로 보기
          </Button>
        }
      />
      <Show when={read.error()}>
        {(error) => (
          <Failed title="나온 곳을 불러오지 못했어요" error={error()} onRetry={read.reload} />
        )}
      </Show>
      <Show when={found()?.length === 0}>
        <Empty icon="talk" title="조건에 맞는 방송에는 나오지 않아요" />
      </Show>
      <ol class={styles.script}>
        <For each={found() ?? []}>
          {(row) => {
            const open = () => opened() === keyOf(row);
            return (
              <li>
                <button
                  type="button"
                  class={styles.line}
                  aria-expanded={open() ? "true" : "false"}
                  onClick={() => {
                    setOpened(open() ? undefined : keyOf(row));
                    props.memory.player.cue({ broadcast: row, at: row.line.startS ?? 0 });
                  }}
                >
                  <span class={styles.moment}>
                    <SaidText said={row.line} original={props.memory.original()} />
                    <span class={styles.meta}>
                      {[
                        dayOf(row.date),
                        formatClock(row.line.startS ?? 0),
                        row.title,
                        songBeside(row.line, row.songTitle),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  </span>
                </button>
                <Show when={open()}>
                  <div class={styles.around}>
                    <Script memory={props.memory} scene={sceneAround(row, row.line)} still />
                    <WatchLink href={watchHref(row, row.line.startS ?? 0)} />
                  </div>
                </Show>
              </li>
            );
          }}
        </For>
      </ol>
    </>
  );
}
