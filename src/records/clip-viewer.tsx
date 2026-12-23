import type { JSX } from "@solidjs/web";
import { DialogClose } from "@ui-sdk/solid/dialog";
import { createMemo, createSignal, Errored, Loading, Show } from "solid-js";
import type { VersionId } from "../desktop/bindings";
import { playbackOf } from "../player/playback";
import { createGain } from "../player/gain";
import { Player, type Media, type PlayerControls, type Range } from "../player/player";
import type { PlayerSource } from "../player/source";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { Menu } from "../ui/components/menu";
import { Viewer } from "../ui/components/viewer";
import styles from "./clip-viewer.module.css";
import { titleOf, type ItemClip } from "./view";

/** Whether a clip starts over at its end, kept until Fermata quits. */
const [repeats, setRepeats] = createSignal(false);

interface Playing {
  media: Media;
  range: Range;
  version: VersionId;
}

/** Plays a clip alone, over the list it was opened from. */
export function ClipViewer(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  found: ItemClip | undefined;
  player: PlayerSource;
  /** Goes to the clip before or after it. */
  previous?: () => void;
  next?: () => void;
  origin: () => HTMLElement | undefined;
  menu: (found: ItemClip) => JSX.Element;
  onDelete: (found: ItemClip) => void;
  onWatch: (found: ItemClip) => void;
}) {
  return (
    <Viewer
      media
      label="클립 보기"
      open={props.open}
      onOpenChange={props.onOpenChange}
      origin={props.origin}
      onDelete={() => props.found && props.onDelete(props.found)}
    >
      <Show when={props.found}>
        {(found) => (
          <>
            <div class={styles.stage}>
              <Errored
                fallback={(error) => (
                  <Empty icon="warning" title="재생하지 못했어요">
                    <ErrorText error={error()} />
                  </Empty>
                )}
              >
                <Loading>
                  <ClipPlayer
                    found={found()}
                    player={props.player}
                    previous={props.previous}
                    next={props.next}
                  />
                </Loading>
              </Errored>
            </div>
            <div class={styles.details}>
              <div class={styles.text}>
                <h2 class={styles.name}>{found().clip.name}</h2>
                <p class={styles.source}>
                  {[titleOf(found()), found().item?.channelName].filter(Boolean).join(" · ")}
                </p>
              </div>
              <IconButton
                icon="repeat"
                label={repeats() ? "반복 끄기" : "반복"}
                active={repeats()}
                size="lg"
                onClick={() => setRepeats(!repeats())}
              />
              <Button icon="film" size="lg" onClick={() => props.onWatch(found())}>
                원래 영상으로
              </Button>
              <Menu
                align="end"
                trigger={(trigger) => (
                  <IconButton {...trigger} icon="more" label="클립 메뉴" size="lg" />
                )}
              >
                {props.menu(found())}
              </Menu>
              <DialogClose
                render={(close) => (
                  <IconButton {...close} icon="close" label="닫기" keys="Esc" size="lg" />
                )}
              />
            </div>
          </>
        )}
      </Show>
    </Viewer>
  );
}

function ClipPlayer(props: {
  found: ItemClip;
  player: PlayerSource;
  previous?: () => void;
  next?: () => void;
}) {
  // A new name plays on.
  const target = createMemo(
    () => {
      const { id, clip } = props.found;
      return { item: id, clip: clip.id, start: clip.start, end: clip.end };
    },
    { equals: (a, b) => a.clip === b.clip && a.start === b.start && a.end === b.end },
  );
  /** `undefined` where the saved media seeks wrong, so only the default player opens it. */
  const playing = createMemo(async (): Promise<Playing | undefined> => {
    const { item, clip } = target();
    const source = props.player;
    const [place, playable] = await Promise.all([
      source.placeClip(item, clip),
      source.playable(item),
    ]);
    const range = { start: place.start ?? 0, end: place.end ?? 0 };
    if (place.version !== null)
      return {
        media: { kind: "file", src: source.mediaUrl(item, place.version) },
        range,
        version: place.version,
      };
    const found = playbackOf({ item, playable, source, online: false });
    return found?.on === "item" ? { media: found.media, range, version: found.version } : undefined;
  });
  const [failed, setFailed] = createSignal<boolean>(() => {
    target();
    return false;
  });
  const gain = createGain(
    () => props.player,
    () => {
      const version = playing()?.version;
      return version === undefined ? undefined : { item: target().item, version };
    },
  );
  let controls: PlayerControls | undefined;
  const open = () => void props.player.open(target().item).catch(() => setFailed(true));
  return (
    <Show
      when={!failed() && playing()}
      keyed
      fallback={
        <Empty
          icon="fileMissing"
          title={failed() ? "재생하지 못했어요" : "앱에서 재생할 수 없어요"}
          action={<Button onClick={open}>기본 플레이어로 열기</Button>}
        />
      }
    >
      {(playing) => (
        <Player
          media={playing.media}
          range={playing.range}
          gain={gain()}
          steps={{ unit: "클립", previous: { go: props.previous }, next: { go: props.next } }}
          onControls={(given) => (controls = given)}
          onEnded={() => {
            if (repeats()) controls?.seek(playing.range.start, true);
          }}
          onError={() => setFailed(true)}
        />
      )}
    </Show>
  );
}
