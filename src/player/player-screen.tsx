import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  Loading,
  onSettled,
  Show,
} from "solid-js";
import { formatPublished } from "../channels/date";
import type { ItemId, Playable, VersionId } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Empty } from "../ui/components/empty";
import { Panel } from "../ui/layout/panel";
import { Player } from "./player";
import { ItemWork } from "../organize/item-work";
import { ChatBeside } from "./chat/chat-panel";
import { chatMap, liveProgram } from "./program";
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
  const clock = createMemo(() => {
    const live = program();
    return live ? chatMap(live) : undefined;
  });
  // A Workspace that cannot answer starts the item from its start.
  const resume = createMemo(() => props.source.resume(props.item).catch(() => null));
  const [gains, setGains] = createSignal(new Map<string, number>());
  let seek: (seconds: number) => void = () => {};
  // Saved every few seconds of playback, and when the page closes.
  let reported: number | undefined;
  let savedAt = 0;

  function save() {
    if (reported === undefined) return;
    savedAt = Date.now();
    props.source.savePosition(props.item, reported).catch(() => undefined);
  }

  function moved(seconds: number) {
    setPosition(seconds);
    reported = seconds;
    if (Date.now() - savedAt >= SAVE_EVERY_MS) save();
  }

  onSettled(() => save);

  // Each file the item plays, measured one at a time. Until then a file plays as it is.
  createEffect(
    () => ({ item: props.item, versions: played(playable()) }),
    ({ item, versions }) => {
      let current = true;
      setGains(new Map());
      void (async () => {
        for (const version of versions) {
          const gain = await props.source.gain(item, version).catch(() => null);
          if (!current) return;
          const src = props.source.mediaUrl(item, version);
          setGains((known) => new Map(known).set(src, gain ?? 1));
        }
      })();
      return () => {
        current = false;
      };
    },
  );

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
              position={position()}
              map={clock()}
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
                  src={props.source.mediaUrl(props.item, playable().version)}
                  program={program()}
                  start={resume() ?? undefined}
                  gains={gains()}
                  onError={() => setProblem("이 파일을 앱에서 재생할 수 없어요.")}
                  onPosition={moved}
                  onScreenshot={async (png, seconds) => {
                    await props.source.saveScreenshot(playable().title, seconds, png);
                  }}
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

/** Seconds between saves of where playback is. */
const SAVE_EVERY_MS = 5_000;

/** The versions an item plays, the representative first. */
function played(playable: Playable): VersionId[] {
  const pieces = playable.program?.pieces ?? [];
  const sounds = pieces.flatMap((piece) => (piece.sound ? [piece.sound.version] : []));
  return [...new Set([playable.version, ...pieces.map((piece) => piece.version), ...sounds])];
}
