import type { JSX } from "@solidjs/web";
import { createMemo, For, Match, onSettled, Show, Switch } from "solid-js";
import type {
  ChannelMoment,
  ChannelTerm,
  MemoryDistribution,
  MemoryHit,
  MemoryStream,
} from "../desktop/bindings";
import { formatClock, formatWhole } from "../ui/format";
import type { Memory } from "./memory";
import styles from "./memory-list.module.css";
import { dayOf, highlightsOf, songBeside, type Row } from "./rows";
import { SaidText } from "./said";

/** A strip over more broadcasts than this gets a hint to narrow it. */
const MANY = 30;
/** Words a broadcast's row names. */
const TERMS = 3;

/** The rows to choose from. The arrow keys move through them. */
export function MemoryList(props: { memory: Memory; indexed: number }) {
  let list: HTMLDivElement | undefined;
  // Going back shows the row that was chosen.
  onSettled(() => {
    list?.querySelector("[data-row][aria-current]")?.scrollIntoView({ block: "nearest" });
  });
  const results = () => {
    const found = props.memory.found.value();
    return props.memory.searching() && found?.kind === "search" ? found.results : undefined;
  };
  /** Cells of the longest strip, so that all of them share one scale. */
  const longest = createMemo(() =>
    Math.max(1, ...(results()?.streams.map(({ cells }) => cells.length) ?? [])),
  );
  return (
    <section class={styles.pane} aria-label="목록">
      <Show when={results()}>
        {(found) => (
          <p class={styles.status}>
            <Show
              when={!props.memory.spread()}
              fallback={props.indexed > MANY && "기간이나 노래로 좁히면 더 뚜렷하게 보여요."}
            >
              {formatWhole(found().hits.length)}건 ·{" "}
              {found().semantic ? "뜻과 단어로 찾음" : "단어로 찾음"}
            </Show>
          </p>
        )}
      </Show>
      <div class={styles.scroller} ref={(element) => (list = element)}>
        <ul class={styles.rows}>
          <For each={props.memory.rows() ?? []} keyed={(row) => row.key}>
            {(row) => <RowLine memory={props.memory} row={row()} longest={longest()} />}
          </For>
        </ul>
      </div>
    </section>
  );
}

function RowLine(props: { memory: Memory; row: Row; longest: number }) {
  const only = <K extends Row["kind"]>(kind: K) =>
    isKind(props.row, kind) ? props.row : undefined;
  const current = () => props.memory.current()?.key === props.row.key;
  return (
    <li class={styles.item} data-kind={props.row.kind}>
      <button
        type="button"
        class={styles.row}
        data-row=""
        aria-current={current() ? "true" : undefined}
        tabindex={current() ? 0 : -1}
        onClick={() => props.memory.choose(props.row.key)}
      >
        <Switch>
          <Match when={only("stream")}>{(row) => <StreamLine stream={row().stream} />}</Match>
          <Match when={only("moment")}>
            {(row) => <MomentLine moment={row().moment} original={props.memory.original()} />}
          </Match>
          <Match when={only("hit")}>
            {(row) => <HitLine hit={row().hit} original={props.memory.original()} />}
          </Match>
          <Match when={only("spread")}>
            {(row) => (
              <>
                <span class={styles.title}>{row().stream.title}</span>
                <span class={styles.meta}>{dayOf(row().stream.date)}</span>
              </>
            )}
          </Match>
          <Match when={only("term")}>{(row) => <TermLine term={row().term} />}</Match>
        </Switch>
      </button>
      <Show when={only("spread")}>
        {(row) => (
          <Strip
            stream={row().stream}
            longest={props.longest}
            chosen={current() ? props.memory.scene()?.at : undefined}
            onChoose={(start) => props.memory.choose(props.row.key, start)}
          />
        )}
      </Show>
    </li>
  );
}

function isKind<K extends Row["kind"]>(row: Row, kind: K): row is Extract<Row, { kind: K }> {
  return row.kind === kind;
}

function StreamLine(props: { stream: MemoryStream }) {
  const facts = () =>
    [
      dayOf(props.stream.date),
      props.stream.durationSeconds !== null && formatClock(props.stream.durationSeconds),
      props.stream.songs.length > 0 && `${props.stream.songs.length}곡`,
    ].filter(Boolean);
  const terms = () => props.stream.terms.slice(0, TERMS).map(({ term }) => term);
  return (
    <>
      <span class={styles.title}>{props.stream.title}</span>
      <span class={styles.meta}>{facts().join(" · ")}</span>
      <Show when={terms().length}>
        <span class={styles.meta} lang="ja">
          {terms().join(", ")}
        </span>
      </Show>
    </>
  );
}

/** What was said at a moment, below what it is about where its label tells. */
function MomentLine(props: { moment: ChannelMoment; original: boolean }) {
  const highlight = () => highlightsOf([props.moment])[0];
  return (
    <>
      <Show when={highlight()?.about}>
        {(about) => (
          <span class={styles.about} lang={about().lang}>
            {about().text}
          </span>
        )}
      </Show>
      <Show when={highlight()?.said}>
        {(said) => (
          <Quoted>
            <SaidText said={said()} original={props.original} />
          </Quoted>
        )}
      </Show>
      <Show when={props.moment.kind === "song_talk" && props.moment.songTitle}>
        {(song) => <span class={styles.meta}>♪ {song()}</span>}
      </Show>
      <Source date={props.moment.date} at={props.moment.tS} title={props.moment.title} />
    </>
  );
}

function HitLine(props: { hit: MemoryHit; original: boolean }) {
  return (
    <>
      <Quoted>
        <SaidText said={props.hit.line} original={props.original} />
      </Quoted>
      <Source
        date={props.hit.date}
        at={props.hit.line.startS ?? props.hit.startS}
        title={props.hit.title}
      />
      <Show when={songBeside(props.hit.line, props.hit.songTitle)}>
        {(song) => <span class={styles.meta}>♪ {song()}</span>}
      </Show>
    </>
  );
}

function Quoted(props: { children: JSX.Element }) {
  return <span class={styles.quote}>{props.children}</span>;
}

/** The broadcast that a quote is from. */
function Source(props: { date: string | null; at: number | null; title: string }) {
  return (
    <span class={styles.meta}>
      {dayOf(props.date)} · {formatClock(props.at ?? 0)} · {props.title}
    </span>
  );
}

function TermLine(props: { term: ChannelTerm }) {
  return (
    <span class={styles.term}>
      <span class={styles.title} lang="ja">
        {props.term.term}
      </span>
      <span class={styles.count}>
        {formatWhole(props.term.streams)}개 방송 · {formatWhole(props.term.count)}회
      </span>
    </span>
  );
}

/** Where along a broadcast the search matches, five minutes a cell. */
function Strip(props: {
  stream: MemoryDistribution;
  longest: number;
  /** Where the chosen cell starts. */
  chosen: number | undefined;
  onChoose: (start: number) => void;
}) {
  return (
    <div
      class={styles.strip}
      style={{ "grid-template-columns": `repeat(${props.longest}, minmax(0, 1fr))` }}
    >
      <For each={props.stream.cells} keyed={false}>
        {(cell) => (
          <Show when={(cell().intensity ?? 0) > 0} fallback={<span class={styles.cell} />}>
            <button
              type="button"
              class={styles.cell}
              // The row leads to the best one, and Tab would stop at every cell.
              tabindex={-1}
              aria-label={`${formatClock(cell().startS ?? 0)}부터 보기`}
              aria-pressed={props.chosen === cell().startS ? "true" : "false"}
              style={{ "--heat": `${Math.round(15 + (cell().intensity ?? 0) * 85)}%` }}
              onClick={() => props.onChoose(cell().startS ?? 0)}
            />
          </Show>
        )}
      </For>
    </div>
  );
}
