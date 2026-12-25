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
  /** The embed found that the video airs now, or no longer does. */
  onLive: (live: boolean) => void;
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
  /** Airs now, as the media says until the embed tells. */
  #live: boolean;
  /** The length YouTube reported while the video aired, which counts once it no longer does. */
  #dropped: number | undefined;
  /** What the person asked for, which a failed engine leaves as it was. */
  #playing = true;

  constructor(
    host: HTMLElement,
    frameClass: string,
    media: OnlineMedia,
    start: number,
    events: OnlineEvents,
    /** `start` holds even where the video airs, as a song's range needs. */
    options: { held?: boolean } = {},
  ) {
    this.#media = media;
    this.#live = media.live ?? false;
    const report = (seconds: number) => {
      this.#dropped = undefined;
      hear(media.video, seconds);
      events.onLength(seconds);
    };
    this.#events = {
      ...events,
      // A broadcast's length grows to wherever YouTube puts its end.
      onLength: (seconds) => {
        if (this.#live) this.#dropped = seconds;
        else report(seconds);
      },
    };
    const embedEvents = {
      ...this.#events,
      onPlaying: (playing: boolean) => this.#onPlaying(playing),
      onError: () => void this.#fallBack(),
      onVideo: ({ live }: { live: boolean }) => {
        if (options.held || live === this.#live) return;
        this.#live = live;
        if (live) embed.goLive();
        events.onLive(live);
        if (!live && this.#dropped !== undefined) report(this.#dropped);
      },
    };
    const embed = new Embed(
      host,
      frameClass,
      media.video,
      media.live ? undefined : start,
      embedEvents,
      {
        live: media.live,
      },
    );
    this.#engine = embed;
  }

  get position() {
    return this.#engine.position;
  }

  frame() {
    return this.#engine.frame?.();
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
      this.#live ? undefined : position,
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
