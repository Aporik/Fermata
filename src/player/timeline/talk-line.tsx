import { Button } from "@ui-sdk/solid/button";
import { For, Show } from "solid-js";
import type { SummarySentence } from "../../desktop/bindings";
import { IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { formatClock } from "../../ui/format";
import { marks, matches, parts, type Range } from "../transcripts/find";
import { EditLine, Line } from "../transcripts/rows";
import type { Edit, Row } from "../transcripts/source";
import { segmentHolds, type Entry } from "./timeline";
import styles from "./timeline.module.css";

type Talk = Exclude<Entry, { kind: "song" }>;

/** A talk segment, a range of rows outside them, or analysed sound without text. */
export function TalkLine(props: {
  entry: Talk;
  /** The entry plays now. */
  current: boolean;
  /** The row that plays now. */
  playingRow: string | undefined;
  playing: boolean;
  expanded: boolean;
  onExpand: (open: boolean) => void;
  /** Rows show as fields. */
  editing: boolean;
  /** Find's words, which marks show in headings, paragraphs and rows. */
  words: string[];
  /** The step of find: this entry's heading and paragraph, or one of its rows. */
  found: { row: string | undefined } | undefined;
  /** Rows a search hit opened the timeline on. */
  hit: ReadonlySet<string>;
  onSeek: (seconds: number) => void;
  onSentence: (sentence: SummarySentence) => void;
  onEdit: (edit: Edit) => void;
}) {
  const rows = (): Row[] => ("rows" in props.entry ? props.entry.rows : []);
  const start = () => ("start" in props.entry ? props.entry.start : undefined);
  const end = () => ("end" in props.entry ? props.entry.end : undefined);
  const segment = () => (props.entry.kind === "talk" ? props.entry.segment : undefined);
  const heading = () => segment()?.heading ?? undefined;
  const preview = () => rows().find((row) => row.kind !== "skipped" && row.text.trim())?.text;
  const at = () => start() ?? rows().find((row) => row.start.at != null)?.start.at ?? undefined;
  // Only a segment that holds every word, as find counts it, marks its heading and paragraph.
  const holds = () => {
    const found = segment();
    return found !== undefined && props.words.length > 0 && segmentHolds(found, props.words);
  };
  const mark = (text: string) => (holds() ? marks(text, props.words) : undefined);

  return (
    <li
      class={styles.entry}
      data-entry={props.entry.key}
      data-kind={props.entry.kind}
      aria-current={props.current ? "true" : undefined}
      data-found={props.found && props.found.row === undefined ? "" : undefined}
    >
      <div class={styles.head} data-highlight="">
        <button
          type="button"
          class={styles.seek}
          disabled={at() === undefined}
          onClick={() => {
            const seconds = at();
            if (seconds !== undefined) props.onSeek(seconds);
          }}
        >
          <span class={styles.time}>
            <Show when={start() !== undefined} fallback="시간 없음">
              {formatClock(start() ?? 0)}
              <Show when={!heading()}>
                {" – "}
                {formatClock(end() ?? 0)}
              </Show>
            </Show>
          </span>
          <Show
            when={heading()}
            fallback={
              <span class={styles.preview}>
                <Show when={props.entry.kind === "quiet"} fallback={preview()}>
                  <Icon name="talk" size={14} />
                </Show>
                {/* Transcription skipped every row here as music. */}
                <Show when={!preview() && rows().length > 0}>
                  <Icon name="music" size={14} />
                </Show>
              </span>
            }
          >
            {(text) => (
              <span class={styles.heading}>
                <Marked text={text()} marks={mark(text())} />
              </span>
            )}
          </Show>
          <Show when={props.current}>
            <span class={styles.bars} data-playing={props.playing ? "" : undefined}>
              <i />
              <i />
              <i />
            </span>
          </Show>
        </button>
        <Show when={rows().length > 0}>
          <IconButton
            icon={props.expanded ? "chevronDown" : "chevronRight"}
            label={props.expanded ? "원문 접기" : "원문 펼치기"}
            size="sm"
            aria-expanded={props.expanded ? "true" : "false"}
            onClick={() => props.onExpand(!props.expanded)}
          />
        </Show>
      </div>
      <Show when={segment()?.sentences.length}>
        <p class={styles.paragraph}>
          <For each={segment()?.sentences ?? []} keyed={false}>
            {(sentence) => (
              <>
                {/* Chromium makes a native button an inline block, which cannot wrap mid-line. */}
                <Button
                  render={(button) => <span {...button} />}
                  class={styles.sentence}
                  data-unavailable={sentence().seek?.start == null ? "" : undefined}
                  onClick={() => props.onSentence(sentence())}
                >
                  <Marked text={sentence().text} marks={mark(sentence().text)} />
                </Button>{" "}
              </>
            )}
          </For>
        </p>
      </Show>
      <Show when={props.expanded && rows().length > 0}>
        <ol class={styles.rows} aria-label="원문">
          <For each={rows()} keyed={(row) => row.key}>
            {(row) => (
              <Show
                when={props.editing}
                fallback={
                  <Line
                    row={row()}
                    current={props.playingRow === row().key}
                    playing={props.playing}
                    marks={props.words.length > 0 ? matches(row().text, props.words) : undefined}
                    found={props.found?.row === row().key || props.hit.has(row().key)}
                    onSeek={() => {
                      const seconds = row().start.at;
                      if (seconds != null) props.onSeek(seconds);
                    }}
                  />
                }
              >
                <EditLine
                  row={row()}
                  current={props.playingRow === row().key}
                  onSeek={() => {
                    const seconds = row().start.at;
                    if (seconds != null) props.onSeek(seconds);
                  }}
                  onEdit={props.onEdit}
                />
              </Show>
            )}
          </For>
        </ol>
      </Show>
    </li>
  );
}

function Marked(props: { text: string; marks: Range[] | undefined }) {
  return (
    <Show when={props.marks?.length ? props.marks : undefined} fallback={props.text}>
      {(found) => (
        <For each={parts(props.text, found())} keyed={false}>
          {(part) => (
            <Show when={part().marked} fallback={part().text}>
              <mark class={styles.mark}>{part().text}</mark>
            </Show>
          )}
        </For>
      )}
    </Show>
  );
}
