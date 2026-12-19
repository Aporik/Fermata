import type { PlayerEvent } from "../../desktop/bindings";
import { type Engine, type EngineEvents, since } from "../engine";
import type { OnlineSource } from "./source";

/** A window that has not reported by then counts as failed. */
const READY_WITHIN_MS = 20_000;
/** A window left by one engine stays this long for the next, so a queue does not reopen it. */
const LINGER_MS = 1_500;
const TICK_MS = 250;
/** The window's player takes this long to follow a command, so its reports wait for it. */
const SETTLE_MS = 1_000;

let closing: ReturnType<typeof setTimeout> | undefined;

/**
 * Plays a YouTube video in the visible window on the signed-in `youtube` profile, which the
 * desktop app reads and drives. Closing the window pauses, and playing opens it again.
 */
export class SignedIn implements Engine {
  readonly #source: OnlineSource;
  readonly #video: string;
  readonly #title: string;
  readonly #events: EngineEvents;
  #open = false;
  #disposed = false;
  #reported: number;
  #reportedAt = performance.now();
  #playing = true;
  #moving = false;
  #ended = false;
  #rate = 1;
  #volume: { level: number; muted: boolean } | undefined;
  #length = 0;
  #commandedAt = 0;
  #deadline: ReturnType<typeof setTimeout> | undefined;
  #tick: ReturnType<typeof setInterval> | undefined;

  constructor(
    source: OnlineSource,
    video: string,
    title: string,
    start: number,
    events: EngineEvents,
  ) {
    this.#source = source;
    this.#video = video;
    this.#title = title;
    this.#events = events;
    this.#reported = Math.max(start, 0);
    events.onPlaying(true);
    this.#start();
  }

  get position(): number {
    const position = this.#reported + (this.#moving ? since(this.#reportedAt, this.#rate) : 0);
    return this.#length > 0 ? Math.min(position, this.#length) : position;
  }

  play() {
    this.#ended = false;
    this.#want(true);
    if (this.#open) this.#control({ kind: "play" });
    else this.#start();
  }

  pause() {
    this.#want(false);
    this.#control({ kind: "pause" });
  }

  seek(seconds: number) {
    const target = Math.max(seconds, 0);
    this.#ended = false;
    this.#report(target);
    this.#control({ kind: "seek", seconds: target });
    this.#events.onTime(target);
  }

  setVolume(volume: number, muted: boolean) {
    this.#volume = { level: volume, muted };
    this.#control({ kind: "volume", level: volume, muted });
  }

  setRate(rate: number) {
    this.#report(this.position);
    this.#rate = rate;
    this.#control({ kind: "rate", rate });
  }

  setGain() {}

  dispose() {
    this.#disposed = true;
    clearTimeout(this.#deadline);
    clearInterval(this.#tick);
    clearTimeout(closing);
    closing = setTimeout(() => void this.#source.close().catch(() => undefined), LINGER_MS);
  }

  #start() {
    clearTimeout(closing);
    this.#open = false;
    clearTimeout(this.#deadline);
    this.#deadline = setTimeout(() => {
      if (!this.#open) this.#fail();
    }, READY_WITHIN_MS);
    this.#source
      .open(this.#video, this.position, this.#title, (event) => this.#receive(event))
      .catch(() => this.#fail());
  }

  #want(playing: boolean) {
    if (this.#playing === playing) return;
    this.#playing = playing;
    this.#events.onPlaying(playing);
  }

  #control(command: Parameters<OnlineSource["control"]>[0]) {
    if (!this.#open || this.#disposed) return;
    this.#commandedAt = performance.now();
    void this.#source.control(command).catch(() => undefined);
  }

  #report(seconds: number) {
    this.#reported = seconds;
    this.#reportedAt = performance.now();
  }

  #fail() {
    if (this.#disposed) return;
    this.dispose();
    this.#want(false);
    this.#events.onError();
  }

  #receive(event: PlayerEvent) {
    if (this.#disposed) return;
    const seconds = event.kind === "state" ? (event.seconds ?? 0) : 0;
    if (event.kind === "closed") {
      this.#open = false;
      this.#moving = false;
      clearInterval(this.#tick);
      this.#want(false);
      return;
    }
    if (event.refused) {
      this.#fail();
      return;
    }
    if (!this.#open) {
      // The window starts as the page left it, so it takes what the player asked for meanwhile.
      this.#open = true;
      clearTimeout(this.#deadline);
      if (this.#volume) this.#control({ kind: "volume", ...this.#volume });
      if (this.#rate !== 1) this.#control({ kind: "rate", rate: this.#rate });
      // A window that did not start on its own may start when told.
      if (this.#playing !== event.playing)
        this.#control({ kind: this.#playing ? "play" : "pause" });
      if (Math.abs(seconds - this.#reported) > 1)
        this.#control({ kind: "seek", seconds: this.#reported });
      else this.#report(seconds);
      clearInterval(this.#tick);
      this.#tick = setInterval(() => {
        if (this.#moving) this.#events.onTime(this.position);
      }, TICK_MS);
    } else {
      this.#report(seconds);
    }
    if (event.length !== null && event.length !== this.#length) {
      this.#length = event.length;
      this.#events.onLength(event.length);
    }
    this.#moving = event.playing;
    // The person can also play or pause in the window itself.
    const settled = performance.now() - this.#commandedAt > SETTLE_MS;
    if (settled && event.playing !== this.#playing && !event.ended) this.#want(event.playing);
    if (!event.playing) this.#events.onTime(this.position);
    if (event.ended && !this.#ended) {
      this.#ended = true;
      this.#want(false);
      this.#events.onEnded();
    }
  }
}
