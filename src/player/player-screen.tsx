import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  Loading,
  onSettled,
  Show,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import { formatPublished } from "../channels/date";
import type { Clip, ItemId, VersionId } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Panel } from "../ui/layout/panel";
import { Player } from "./player";
import { ItemWork } from "../organize/item-work";
import { ChatBeside } from "./chat/chat-panel";
import { exportClip } from "./clips/export";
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
  const [gain, setGain] = createSignal(1);
  /** Another version that plays alone, in its own seconds, where a clip lies outside the page's. */
  const [alone, setAlone] = createSignal<{ version: VersionId; start: number }>();
  /** The same, for playback events, which arrive outside any tracking scope. */
  let playingAlone = false;
  function showAlone(shown: { version: VersionId; start: number } | undefined) {
    playingAlone = shown !== undefined;
    setAlone(shown);
  }
  /** Where the page's own playback starts again after a version played alone. */
  const [back, setBack] = createSignal<number>();
  let seek: (seconds: number, play?: boolean) => void = () => {};
  // Saved at most every few seconds, the last position always, and when the page closes.
  let reported: number | undefined;
  let savedAt = Date.now();
  let pending: ReturnType<typeof setTimeout> | undefined;

  function save() {
    clearTimeout(pending);
    pending = undefined;
    if (reported === undefined) return;
    savedAt = Date.now();
    props.source.savePosition(props.item, reported).catch(() => undefined);
  }

  function moved(seconds: number) {
    // A version played alone counts its own seconds, not the item's.
    if (playingAlone) return;
    setPosition(seconds);
    reported = seconds;
    const wait = savedAt + SAVE_EVERY_MS - Date.now();
    if (wait <= 0) save();
    else pending ??= setTimeout(save, wait);
  }

  onSettled(() => () => save());

  /** The version shown at `seconds`, which a clip marked there is made on. */
  function versionAt(seconds: number): VersionId | undefined {
    if (alone()) return undefined;
    const piece = playable().program?.pieces.find(
      (found) => (found.start ?? 0) <= seconds && seconds < (found.end ?? 0),
    );
    return piece ? (piece.sound?.version ?? piece.version) : playable().version;
  }

  /** Plays a clip from its start, on the version that holds it when the page's own lacks it. */
  async function openClip(clip: Clip) {
    try {
      const place = await props.source.placeClip(props.item, clip.id);
      const start = place.start ?? 0;
      const shown = alone();
      if (place.version === null) {
        if (!shown) return seek(start, true);
        setBack(start);
        showAlone(undefined);
      } else if (shown?.version === place.version) {
        seek(start, true);
      } else {
        if (!shown) setBack(position());
        showAlone({ version: place.version, start });
      }
    } catch (error) {
      toast.error("클립을 열지 못했어요.", { description: String(error) });
    }
  }

  // The representative's loudness sets the whole item's, so a program keeps one level across its
  // files. Until it is measured the item plays as it is.
  createEffect(
    () => playable().version,
    (version) => {
      let current = true;
      void props.source
        .gain(props.item, version)
        .catch(() => null)
        .then((found) => {
          if (current) setGain(found ?? 1);
        });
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
                  src={props.source.mediaUrl(props.item, alone()?.version ?? playable().version)}
                  program={alone() ? undefined : program()}
                  start={alone()?.start ?? back() ?? playable().resume ?? undefined}
                  gain={gain()}
                  onError={() => setProblem("이 파일을 앱에서 재생할 수 없어요.")}
                  onPosition={moved}
                  onScreenshot={
                    playable().video
                      ? (png, seconds) => props.source.saveScreenshot(props.item, seconds, png)
                      : undefined
                  }
                  onSeeker={(found) => (seek = found)}
                />
              </Show>
            </ChatBeside>
            <div class={styles.details}>
              <Show when={alone()}>
                <div>
                  <Button size="sm" icon="reset" onClick={() => showAlone(undefined)}>
                    원래 영상으로
                  </Button>
                </div>
              </Show>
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
            <ItemWork
              item={props.item}
              position={position()}
              onSeek={(seconds) => {
                if (!playingAlone) return seek(seconds);
                setBack(seconds);
                showAlone(undefined);
              }}
              clips={{
                version: versionAt(position()),
                video: playable().video,
                onOpen: (clip) => void openClip(clip),
                onExport: (clip, mode) =>
                  void exportClip({ source: props.source, item: props.item, clip, mode }),
              }}
            />
          </Loading>
        </Errored>
      </div>
    </Panel>
  );
}

/** Seconds between saves of where playback is. */
const SAVE_EVERY_MS = 5_000;
