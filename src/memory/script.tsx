import { createEffect, createMemo, For, Match, Show, Switch } from "solid-js";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { formatClock } from "../ui/format";
import { createLatest } from "./latest";
import type { Memory } from "./memory";
import styles from "./memory-reader.module.css";
import { lineAt, type Scene, scriptOf } from "./rows";
import { SaidText } from "./said";

/** The script around a scene. A click on a line moves the preview there. */
export function Script(props: {
  memory: Memory;
  scene: Scene;
  /** Leaves the scrolling where it is, as below the row that opened it. */
  still?: boolean;
}) {
  let list: HTMLOListElement | undefined;
  const asked = createMemo(
    () => ({
      item: props.scene.broadcast.item,
      at: props.scene.at,
      center: props.scene.center,
      reach: props.scene.reach,
      marked: props.scene.said !== undefined,
    }),
    { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  );
  const read = createLatest(asked, async (scene) => {
    const source = props.memory.source();
    const [lines, detail] = await Promise.all([
      source.context(scene.item, scene.center, scene.reach),
      source.detail(scene.item),
    ]);
    const { center, reach } = scene;
    return {
      scene,
      lines,
      rows: scriptOf(lines, detail?.songs ?? [], center - reach, center + reach),
      target: scene.marked ? lineAt(lines, scene.at) : undefined,
    };
  });
  const script = () => {
    const found = read.value();
    return found?.scene.item === asked().item ? found : undefined;
  };
  /** The preview is on this script's broadcast. */
  const active = createMemo(() =>
    props.memory.player.broadcast()?.item === asked().item
      ? lineAt(script()?.lines ?? [], props.memory.player.seconds())
      : undefined,
  );
  createEffect(
    () => (props.still ? undefined : script()?.target),
    (target) => {
      const line = target && list?.querySelector<HTMLElement>("[data-target]");
      const reader = line?.closest("[data-reader]");
      if (!line || !reader) return;
      const { top } = line.getBoundingClientRect();
      reader.scrollTop += top - reader.getBoundingClientRect().top - reader.clientHeight / 3;
    },
  );
  function note() {
    const line = active() ?? props.scene.said;
    if (!line) return;
    const at = active()?.startS ?? props.scene.at;
    void props.memory.note(props.scene.broadcast, at, line);
  }
  return (
    <>
      <div class={styles.tools}>
        <Button size="sm" icon="edit" disabled={!active() && !props.scene.said} onClick={note}>
          메모에 남기기
        </Button>
      </div>
      <Show when={read.error()}>
        {(error) => (
          <p class={styles.meta}>
            <ErrorText error={error()} />
          </p>
        )}
      </Show>
      <ol class={styles.script} ref={(element) => (list = element)} aria-label="스크립트">
        <For each={script()?.rows ?? []}>
          {(row) => (
            <li>
              <Switch>
                <Match when={row.kind === "song" && row}>
                  {(song) => (
                    <button
                      type="button"
                      class={styles.song}
                      onClick={() => props.memory.player.seek(song().start)}
                    >
                      ♪ {song().song.title}
                    </button>
                  )}
                </Match>
                <Match when={row.kind === "line" && row}>
                  {(line) => (
                    <button
                      type="button"
                      class={styles.line}
                      data-target={line().line === script()?.target ? "" : undefined}
                      data-lyric={line().line.isLyric ? "" : undefined}
                      aria-current={line().line === active() ? "true" : undefined}
                      onClick={() => props.memory.player.seek(line().start)}
                    >
                      <span class={styles.time}>{formatClock(line().start)}</span>
                      <SaidText said={line().line} original={props.memory.original()} />
                    </button>
                  )}
                </Match>
              </Switch>
            </li>
          )}
        </For>
      </ol>
    </>
  );
}
