import type { Engine, EngineEvents } from "../engine";
import { Embed } from "./embed";
import { hear } from "./heard";

/** A YouTube video to play online. */
export interface OnlineMedia {
  video: string;
  /** Plays a broadcast at its live edge, which has no place to seek to and no known length. */
  live?: boolean;
}

type OnlineEvents = EngineEvents & {
  onRate: (rate: number) => void;
  /** The embed found that the video airs now, or no longer does. */
  onLive: (live: boolean) => void;
};

/** Plays a YouTube video in the public embed, and follows whether it airs. */
export class Online implements Engine {
  readonly #embed: Embed;
  /** Airs now, as the media says until the embed tells. */
  #live: boolean;
  /** The length YouTube reported while the video aired, which counts once it no longer does. */
  #dropped: number | undefined;

  constructor(
    host: HTMLElement,
    frameClass: string,
    media: OnlineMedia,
    start: number,
    events: OnlineEvents,
    /** `start` holds even where the video airs, as a song's range needs. */
    options: { held?: boolean } = {},
  ) {
    this.#live = media.live ?? false;
    const report = (seconds: number) => {
      this.#dropped = undefined;
      hear(media.video, seconds);
      events.onLength(seconds);
    };
    this.#embed = new Embed(
      host,
      frameClass,
      media.video,
      media.live ? undefined : start,
      {
        ...events,
        // A broadcast's length grows to wherever YouTube puts its end.
        onLength: (seconds) => {
          if (this.#live) this.#dropped = seconds;
          else report(seconds);
        },
        onVideo: ({ live }) => {
          if (options.held || live === this.#live) return;
          this.#live = live;
          if (live) this.#embed.goLive();
          events.onLive(live);
          if (!live && this.#dropped !== undefined) report(this.#dropped);
        },
      },
      { live: media.live },
    );
  }

  get position() {
    return this.#embed.position;
  }

  frame() {
    return this.#embed.frame();
  }

  play() {
    this.#embed.play();
  }

  pause() {
    this.#embed.pause();
  }

  seek(seconds: number) {
    this.#embed.seek(seconds);
  }

  setVolume(volume: number, muted: boolean) {
    this.#embed.setVolume(volume, muted);
  }

  setRate(rate: number) {
    this.#embed.setRate(rate);
  }

  dispose() {
    this.#embed.dispose();
  }
}
