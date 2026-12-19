import { For } from "solid-js";
import type { Trend } from "../desktop/bindings";
import styles from "./trend.module.css";

const dayFormat = new Intl.DateTimeFormat("ko-KR", { month: "long", day: "numeric" });

/** Performances per day over the last 30 days, and the 30 before for comparison. */
export function TrendBars(props: { trend: Trend }) {
  const most = () => Math.max(1, ...props.trend.days);
  const dayOf = (index: number) => {
    const date = new Date();
    date.setDate(date.getDate() - (props.trend.days.length - 1 - index));
    return dayFormat.format(date);
  };
  return (
    <figure class={styles.trend}>
      <div
        class={styles.bars}
        role="img"
        aria-label={`최근 30일 ${props.trend.recent}회, 이전 30일 ${props.trend.previous}회`}
      >
        <For each={props.trend.days}>
          {(count, index) => (
            <span class={styles.day} title={`${dayOf(index())} · ${count}회`}>
              <span
                class={styles.bar}
                data-empty={count === 0 ? "" : undefined}
                style={{ height: `${count === 0 ? 2 : Math.max(4, (count / most()) * 100)}%` }}
              />
            </span>
          )}
        </For>
      </div>
      <figcaption class={styles.caption}>
        <span>최근 30일 {props.trend.recent}회</span>
        <span>이전 30일 {props.trend.previous}회</span>
      </figcaption>
    </figure>
  );
}
