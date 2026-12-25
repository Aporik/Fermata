import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, For, Match, omit, Show, Switch } from "solid-js";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { createLatest } from "./latest";
import type { Memory } from "./memory";
import styles from "./memory-reader.module.css";
import { lineAt, type Scene, scriptOf } from "./rows";
import { SaidText } from "./said";

/** A line of the script. Pointing at one that reads chat, or moving the focus to it, shows `chat`. */
function Line(
  props: Pick<
    JSX.ButtonHTMLAttributes<HTMLButtonElement>,
    "aria-current" | "children" | "onClick"
  > & { chat: string },
) {
  const button = omit(props, "chat");
  return (
    <Show when={props.chat} fallback={<button type="button" class={styles.line} {...button} />}>
      {(chat) => (
        <Tooltip
          label={`채팅: ${chat()}`}
          type="button"
          class={styles.line}
          data-read-aloud=""
          {...button}
        />
      )}
    </Show>
  );
}

/** The script around a scene. A click on a line moves the preview there. */
export function Script(props: {
  memory: Memory;
  scene: Scene;
  /** Leaves the scrolling where it is, as below the row that opened it. */
  still?: boolean;
}) {
  let list: HTMLOListElement | undefined;
  const read = createLatest(
    () => ({
      item: props.scene.broadcast.item,
      at: props.scene.at,
      center: props.scene.center,
      reach: props.scene.reach,
      marked: props.scene.said !== undefined,
      revision: props.memory.revision(),
    }),
    async ({ item, at, center, reach, marked }) => {
      const context = await props.memory.source().context(item, center, reach);
      return {
        at,
        lines: context.lines,
        rows: scriptOf(context),
        target: marked ? lineAt(context.lines, at) : undefined,
      };
    },
    (answered, asked) => answered.item === asked.item,
  );
  const script = read.value;
  /** The preview is on this script's broadcast. */
  const active = createMemo(() =>
    props.memory.player.broadcast()?.item === props.scene.broadcast.item
      ? lineAt(script()?.lines ?? [], props.memory.player.seconds())
      : undefined,
  );
  /**
   * The scene to scroll to, once it is read. Reading it again leaves the scrolling alone, and
   * opening its passage again returns to it.
   */
  const target = createMemo(() => {
    const found = script();
    if (props.still || !found?.target || found.at !== props.scene.at) return undefined;
    return `${props.scene.broadcast.item} ${found.at}`;
  });
  createEffect(
    () => ({ target: target(), reveal: props.memory.summary.reveal() }),
    ({ target, reveal }, last) => {
      const reader = list?.closest("[data-reader]");
      if (!reader) return;
      const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
      // A low window can cut the reader off below.
      if (last && last.reveal !== reveal)
        reader.scrollIntoView({ block: "nearest", behavior: still ? "instant" : "smooth" });
      if (target === undefined) return;
      const line = list?.querySelector<HTMLElement>("[data-target]");
      if (!line) return;
      const { top, height } = line.getBoundingClientRect();
      const above = top - reader.getBoundingClientRect().top;
      const again = last?.target === target;
      // Within the script that is open, the way there shows. Another one opens in place.
      reader.scrollBy({
        top: above - (reader.clientHeight - height) / 2,
        behavior: again && !still ? "smooth" : "instant",
      });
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
                    <Line
                      chat={line()
                        .read.map(({ chatText }) => chatText)
                        .join(" · ")}
                      data-target={line().line === script()?.target ? "" : undefined}
                      data-lyric={line().line.isLyric ? "" : undefined}
                      aria-current={line().line === active() ? "true" : undefined}
                      onClick={() => props.memory.player.seek(line().start)}
                    >
                      <span class={styles.time}>{formatClock(line().start)}</span>
                      <SaidText said={line().line} original={props.memory.original()} />
                    </Line>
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
