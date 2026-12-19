import { For } from "solid-js";
import type { ChannelSinging } from "../desktop/bindings";
import { formatDuration } from "../ui/format";
import styles from "./facts.module.css";

interface Fact {
  label: string;
  value: string;
  /** Says more than fits in the value. */
  title?: string;
}

/** Singing time and its share of the analyzed time, or nothing before any analysis. */
function singingTime(singing: ChannelSinging): Fact {
  const heard = singing.singing ?? 0;
  const analyzed = singing.analyzed ?? 0;
  if (analyzed <= 0) return { label: "노래 시간", value: "분석 전" };
  const share = Math.round((heard / analyzed) * 100);
  return {
    label: "노래 시간",
    value: `${formatDuration(heard)} · ${share}%`,
    title: `분석한 ${formatDuration(analyzed)} 중 ${share}%`,
  };
}

function factsOf(singing: ChannelSinging): Fact[] {
  return [
    { label: "노래 방송", value: `${singing.sung} / ${singing.items}` },
    { label: "공연", value: `${singing.performances}회` },
    { label: "레퍼토리", value: `${singing.songs}곡` },
    singingTime(singing),
  ];
}

/** A channel's singing in one line. */
export function SingingFacts(props: { singing: ChannelSinging }) {
  return (
    <span class={styles.line}>
      <For each={factsOf(props.singing).slice(1)}>
        {(fact) => (
          <span title={fact.title}>
            {fact.label} {fact.value}
          </span>
        )}
      </For>
    </span>
  );
}

/** A channel's singing as tiles. */
export function SingingTiles(props: { singing: ChannelSinging }) {
  return (
    <dl class={styles.tiles}>
      <For each={factsOf(props.singing)}>
        {(fact) => (
          <div class={styles.tile} title={fact.title}>
            <dt>{fact.label}</dt>
            <dd>{fact.value}</dd>
          </div>
        )}
      </For>
    </dl>
  );
}
