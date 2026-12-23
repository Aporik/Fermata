import { createMemo, createSignal, onCleanup, Show } from "solid-js";
import type { ItemId, Playable } from "../desktop/bindings";
import { createGain } from "../player/gain";
import { Glow, glows, setGlows } from "../player/glow";
import { heardLength } from "../player/online/heard";
import type { Playback } from "../player/playback";
import { Player, type PlayerControls } from "../player/player";
import { ITEM_CLOCK, remoteClock, sameClock, type Clock } from "../player/setlists/source";
import type { PlayerSource } from "../player/source";
import { createTranscript } from "../player/transcripts/transcripts";
import styles from "./shorts-screen.module.css";

/** Plays one Short from its start, over and over. */
export function PlayingShort(props: {
  item: ItemId;
  playable: Playable;
  playback: Exclude<Playback, { on: "outside" }>;
  source: PlayerSource;
  onControls: (controls: PlayerControls) => void;
  onFullscreen: () => void;
  onError: () => void;
}) {
  const [length, setLength] = createSignal(0);
  const version = createMemo(() =>
    props.playback.on === "item" ? props.playback.version : undefined,
  );
  const gain = createGain(
    () => props.source,
    () => {
      const saved = version();
      return saved === undefined ? undefined : { item: props.item, version: saved };
    },
  );

  const clock = createMemo(
    (): Clock =>
      props.playback.on === "item"
        ? ITEM_CLOCK
        : remoteClock(length() || heardLength(props.playback.media.online.video)),
    { equals: sameClock },
  );
  const transcript = createTranscript({
    item: () => props.item,
    source: props.source.transcripts,
    clock,
    saved: () => version() !== undefined,
    // The feed only shows captions, so it follows no transcription.
    hasMedia: () => false,
    alone: () => null,
    pick: () => undefined,
  });

  const glow = createMemo(() => {
    if (!glows()) return undefined;
    const made = new Glow();
    onCleanup(() => made.close());
    return made;
  });
  /** A file's picture shows. Until then the thumbnail does, where the player would be black. */
  const [seen, setSeen] = createSignal(false);
  const waiting = () => version() !== undefined && props.playable.video && !seen();

  let controls: PlayerControls | undefined;
  return (
    <>
      <Show when={glow()}>{(light) => light().around}</Show>
      <div class={styles.stage} data-waiting={waiting() ? "" : undefined}>
        <Player
          media={props.playback.media}
          captions={transcript.captions()}
          gain={gain()}
          glow={glow()}
          light={{ on: glows(), toggle: () => setGlows(!glows()) }}
          feed
          onFullscreen={props.onFullscreen}
          onPicture={(size) => setSeen(size !== undefined)}
          onLength={setLength}
          onEnded={() => controls?.seek(0, true)}
          onError={props.onError}
          onControls={(found) => {
            controls = found;
            props.onControls(found);
          }}
        />
      </div>
    </>
  );
}
