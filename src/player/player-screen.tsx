import { createEffect, createMemo, createSignal, Errored, Loading, Show } from "solid-js";
import { formatPublished } from "../channels/date";
import type { ItemId } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Empty } from "../ui/components/empty";
import { Panel } from "../ui/layout/panel";
import { Player } from "./player";
import { ItemWork } from "../organize/item-work";
import { ChatBeside, type ChatClock } from "./chat/chat-panel";
import { broadcastAt, liveProgram } from "./program";
import type { PlayerSource } from "./source";
import styles from "./player-screen.module.css";

/**
 * The watch page of one item, which plays its representative version, or a live item's bar of
 * broadcast time across its versions.
 */
export function PlayerScreen(props: { item: ItemId; source: PlayerSource }) {
  const playable = createMemo(() => props.source.playable(props.item));
  const seekable = createMemo(() => playable().seekable);
  const program = createMemo(() => {
    const found = playable().program;
    return found ? liveProgram(props.item, found, props.source) : undefined;
  });
  const [problem, setProblem] = createSignal<string>();
  /** In the item's clock: seconds on a live item's bar, else the file's seconds. */
  const [position, setPosition] = createSignal(0);
  const chatClock = createMemo((): ChatClock => {
    const live = program();
    return live
      ? { kind: "broadcast", seconds: broadcastAt(live, position()) }
      : { kind: "file", seconds: position() };
  });
  let seek: (seconds: number) => void = () => {};

  // The webview would seek it to the wrong place.
  createEffect(
    () => seekable(),
    (inApp) => {
      if (!inApp) props.source.open(props.item).catch((error) => setProblem(String(error)));
    },
  );

  return (
    <Panel fixed>
      <div class={styles.watch}>
        <Errored fallback={(error) => <Alert tone="danger" title={String(error())} />}>
          <Loading
            fallback={
              <div class={styles.skeleton} role="status" aria-label="불러오는 중">
                <div class={styles.frame} />
                <span />
                <span />
              </div>
            }
          >
            <Show when={problem()}>{(text) => <Alert tone="danger" title={text()} />}</Show>
            <ChatBeside
              item={props.item}
              version={playable().version}
              clock={chatClock()}
              source={props.source.chat}
            >
              <Show
                when={seekable()}
                fallback={
                  <Show when={!problem()}>
                    <div class={styles.frame}>
                      <Empty icon="play" title="기본 플레이어에서 열었어요">
                        이 파일은 시간 정보가 어긋나 앱에서 정확히 이동할 수 없어요.
                      </Empty>
                    </div>
                  </Show>
                }
              >
                <Player
                  src={
                    program() ? undefined : props.source.mediaUrl(props.item, playable().version)
                  }
                  program={program()}
                  onError={() => setProblem("이 파일을 앱에서 재생할 수 없어요.")}
                  onPosition={setPosition}
                  onSeeker={(found) => (seek = found)}
                />
              </Show>
            </ChatBeside>
            <div class={styles.details}>
              <h1 class={styles.title}>{playable().title}</h1>
              <Show when={playable().channel}>
                {(channel) => (
                  <a class={styles.channel} href={`#channel/${channel().id}`}>
                    <Avatar name={channel().name} size="md" />
                    <span>{channel().name}</span>
                  </a>
                )}
              </Show>
              <Show when={playable().published || playable().description}>
                <section class={styles.description} aria-label="설명">
                  <Show when={playable().published}>
                    {(published) => (
                      <p class={styles.facts}>{formatPublished(published()).label}</p>
                    )}
                  </Show>
                  <Show when={playable().description}>{(text) => <p>{text()}</p>}</Show>
                </section>
              </Show>
            </div>
            <ItemWork item={props.item} position={position()} onSeek={(seconds) => seek(seconds)} />
          </Loading>
        </Errored>
      </div>
    </Panel>
  );
}
