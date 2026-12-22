import { For } from "solid-js";
import type { ChannelSinging } from "../desktop/bindings";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { formatDuration } from "../ui/format";
import styles from "./facts.module.css";

interface Fact {
  value: string;
  /** Says more than fits in the value. */
  title?: string;
}

/** Singing time and its share of the analyzed time, or nothing before any analysis. */
function singingTime(singing: ChannelSinging): Fact {
  const heard = singing.singing ?? 0;
  const analyzed = singing.analyzed ?? 0;
  if (analyzed <= 0) return { value: "분석 전" };
  const share = Math.round((heard / analyzed) * 100);
  return {
    value: `${formatDuration(heard)} · ${share}%`,
    title: `분석한 ${formatDuration(analyzed)} 중 ${share}%`,
  };
}

const facts: { label: string; of: (singing: ChannelSinging) => Fact }[] = [
  { label: "노래 방송", of: ({ sung, items }) => ({ value: `${sung} / ${items}` }) },
  { label: "공연", of: ({ performances }) => ({ value: `${performances}회` }) },
  { label: "레퍼토리", of: ({ songs }) => ({ value: `${songs}곡` }) },
  { label: "노래 시간", of: singingTime },
];

/** A channel's singing as tiles, which hold their places until it is read. */
export function SingingTiles(props: { singing?: ChannelSinging }) {
  return (
    <dl class={styles.tiles}>
      <For each={facts}>
        {({ label, of }) => {
          const fact = () => props.singing && of(props.singing);
          return (
            <div class={styles.tile} title={fact()?.title}>
              <dt>{label}</dt>
              <dd class={{ [skeleton.place]: !fact() }}>{fact()?.value ?? <Bar width="64px" />}</dd>
            </div>
          );
        }}
      </For>
    </dl>
  );
}
