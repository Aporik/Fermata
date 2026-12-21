import type { Engine, EngineEvents } from "../engine";
import { Embed } from "./embed";
import { hear } from "./heard";
import { SignedIn } from "./signed-in";
import type { OnlineSource } from "./source";

/** A YouTube video to play online. */
export interface OnlineMedia {
  video: string;
  /** Names the signed-in window. */
  title: string;
  source: OnlineSource;
  /** Plays a broadcast at its live edge, which has no place to seek to and no known length. */
  live?: boolean;
}

type OnlineEvents = EngineEvents & {
  onElsewhere: (elsewhere: boolean) => void;
  onRate: (rate: number) => void;
};

/**
 * Plays a YouTube video in the public embed, and once that refuses it, in the signed-in window
 * when the `youtube` profile holds a session. Fails when neither plays it.
 */
export class Online implements Engine {
  readonly #media: OnlineMedia;
  readonly #events: OnlineEvents;
  #engine: Engine;
  #disposed = false;
  #volume: [number, boolean] = [1, false];
  #rate = 1;
  /** What the person asked for, which a failed engine leaves as it was. */
  #playing = true;

  constructor(
    host: HTMLElement,
    frameClass: string,
    media: OnlineMedia,
    start: number,
    events: OnlineEvents,
  ) {
    this.#media = media;
    this.#events = {
      ...events,
      onLength: (seconds) => {
        if (media.live) return;
        hear(media.video, seconds);
        events.onLength(seconds);
      },
    };
    const embedEvents = {
      ...this.#events,
      onPlaying: (playing: boolean) => this.#onPlaying(playing),
      onError: () => void this.#fallBack(),
    };
    this.#engine = new Embed(
      host,
      frameClass,
      media.video,
      media.live ? undefined : start,
      embedEvents,
      {
        live: media.live,
      },
    );
  }

  get position() {
    return this.#engine.position;
  }

  play() {
    this.#engine.play();
  }

  pause() {
    this.#engine.pause();
  }

  seek(seconds: number) {
    this.#engine.seek(seconds);
  }

  setVolume(volume: number, muted: boolean) {
    this.#volume = [volume, muted];
    this.#engine.setVolume(volume, muted);
  }

  setRate(rate: number) {
    this.#rate = rate;
    this.#engine.setRate(rate);
  }

  dispose() {
    this.#disposed = true;
    this.#engine.dispose();
    this.#events.onElsewhere(false);
  }

  #onPlaying(playing: boolean) {
    this.#playing = playing;
    this.#events.onPlaying(playing);
  }

  async #fallBack() {
    const position = this.#engine.position;
    const signedIn = await this.#media.source.signedIn().catch(() => false);
    if (this.#disposed) return;
    if (!signedIn) {
      this.#onPlaying(false);
      this.#events.onError();
      return;
    }
    const playing = this.#playing;
    this.#engine = new SignedIn(
      this.#media.source,
      this.#media.video,
      this.#media.title,
      this.#media.live ? undefined : position,
      {
        ...this.#events,
        onPlaying: (now) => this.#onPlaying(now),
      },
    );
    this.#engine.setVolume(...this.#volume);
    this.#engine.setRate(this.#rate);
    if (!playing) this.#engine.pause();
    this.#events.onElsewhere(true);
  }
}
