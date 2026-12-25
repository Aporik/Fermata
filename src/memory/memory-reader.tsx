import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, Match, Show, Switch } from "solid-js";
import { Icon } from "../ui/components/icon";
import { formatClock } from "../ui/format";
import type { Memory } from "./memory";
import styles from "./memory-reader.module.css";
import { RagPanel } from "./rag-panel";
import { dayOf, type Scene, watchHref } from "./rows";
import { Script } from "./script";
import { StreamReader } from "./stream-reader";
import { TermReader } from "./term-reader";

/** What the chosen row leads to: a broadcast, the script around a moment, or a word. */
export function MemoryReader(props: { memory: Memory }) {
  let scroller: HTMLDivElement | undefined;
  /** Names what is open. A passage of the summary can be what already was, which stays in place. */
  const view = createMemo(() => {
    const row = props.memory.current();
    if (row?.kind === "stream" || row?.kind === "term") return `${row.kind} ${row.key}`;
    const scene = props.memory.scene();
    return scene && `${scene.broadcast.item} ${scene.at}`;
  });
  createEffect(
    () => view(),
    () => {
      if (scroller) scroller.scrollTop = 0;
    },
  );
  const stream = () => {
    const row = props.memory.current();
    return row?.kind === "stream" ? row.stream : undefined;
  };
  const term = () => {
    const row = props.memory.current();
    return row?.kind === "term" ? row.term : undefined;
  };
  return (
    <div class={styles.pane}>
      <Show when={props.memory.summary.state().kind !== "idle"}>
        <RagPanel memory={props.memory} />
      </Show>
      <div class={styles.reader} data-reader="" ref={(element) => (scroller = element)}>
        <Switch>
          <Match when={stream()}>
            {(stream) => <StreamReader memory={props.memory} stream={stream()} />}
          </Match>
          <Match when={term()}>
            {(term) => <TermReader memory={props.memory} term={term()} />}
          </Match>
          <Match when={props.memory.scene()}>
            {(scene) => <SceneReader memory={props.memory} scene={scene()} />}
          </Match>
        </Switch>
      </div>
    </div>
  );
}

function SceneReader(props: { memory: Memory; scene: Scene }) {
  return (
    <>
      <ReaderHead
        title={props.scene.broadcast.title}
        facts={[dayOf(props.scene.broadcast.date), formatClock(props.scene.at)]}
        action={<WatchLink href={watchHref(props.scene.broadcast, props.scene.at)} />}
      />
      <Script memory={props.memory} scene={props.scene} />
    </>
  );
}

/** What is open, with where it leads. */
export function ReaderHead(props: {
  title: string;
  facts: string[];
  /** The title is as it was said, not in Korean. */
  spoken?: boolean;
  action: JSX.Element;
}) {
  return (
    <header class={styles.head}>
      <div class={styles.name}>
        <h2 class={styles.title} lang={props.spoken ? "ja" : undefined}>
          {props.title}
        </h2>
        <Show when={props.facts.length}>
          <p class={styles.meta}>{props.facts.join(" · ")}</p>
        </Show>
      </div>
      {props.action}
    </header>
  );
}

export function WatchLink(props: { href: string }) {
  return (
    <a class={styles.link} href={props.href}>
      시청 화면에서 열기
      <Icon name="chevronRight" size={14} />
    </a>
  );
}
