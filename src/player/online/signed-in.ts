import type { PlayerEvent } from "../../desktop/bindings";
import type { Engine, EngineEvents } from "../engine";
import { pngOf } from "./png";
import { LIVE_EDGE, Reported } from "./reported";
import type { OnlineSource } from "./source";

/** A window silent this long, since it opened or since its last reading, failed. */
const SILENT_MS = 20_000;
/** A deadline that fires this much late was suspended, as when the computer slept. */
const LATE_MS = 5_000;
/** Without a fresh reading, the position moves on by the clock this many seconds at most. */
const COAST = 2;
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
  readonly #clock: Reported;
  readonly #live: boolean;
  #open = false;
  #disposed = false;
  /** What the person asked for. */
  #playing = true;
  #ended = false;
  #rate = 1;
  #volume: { level: number; muted: boolean } | undefined;
  #commandedAt = 0;
  #deadline: ReturnType<typeof setTimeout> | undefined;
  #tick: ReturnType<typeof setInterval> | undefined;

  /** Starts at `start`, or a broadcast at its live edge without one. */
  constructor(
    source: OnlineSource,
    video: string,
    title: string,
    start: number | undefined,
    events: EngineEvents,
  ) {
    this.#source = source;
    this.#video = video;
    this.#title = title;
    this.#events = events;
    this.#live = start === undefined;
    this.#clock = new Reported(start ?? 0, COAST);
    events.onPlaying(true);
    this.#start();
  }

  get position(): number {
    return this.#clock.position;
  }

  frame() {
    return this.#open ? this.#source.frame().then(pngOf) : undefined;
  }

  play() {
    this.#ended = false;
    // A paused broadcast goes on from where it stopped, behind the chat.
    if (this.#live && !this.#playing) this.#control({ kind: "seek", seconds: LIVE_EDGE });
    this.#want(true);
    if (this.#open) this.#control({ kind: "play" });
    else this.#start();
  }

  pause() {
    this.#want(false);
    this.#control({ kind: "pause" });
  }

  seek(seconds: number) {
    this.#ended = false;
    const target = this.#clock.seek(seconds);
    this.#control({ kind: "seek", seconds: target });
    this.#events.onTime(target);
  }

  setVolume(volume: number, muted: boolean) {
    this.#volume = { level: volume, muted };
    this.#control({ kind: "volume", level: volume, muted });
  }

  setRate(rate: number) {
    this.#clock.setRate(rate);
    this.#rate = rate;
    this.#control({ kind: "rate", rate });
  }

  dispose() {
    if (this.#disposed) return;
    // The window stays a while for the next engine, silent meanwhile.
    this.#control({ kind: "pause" });
    this.#disposed = true;
    clearTimeout(this.#deadline);
    clearInterval(this.#tick);
    clearTimeout(closing);
    closing = setTimeout(() => void this.#source.close().catch(() => undefined), LINGER_MS);
  }

  #start() {
    clearTimeout(closing);
    this.#open = false;
    this.#expect();
    this.#source
      .open(this.#video, this.#live ? null : this.position, this.#title, (event) =>
        this.#receive(event),
      )
      .catch(() => this.#fail());
  }

  /** Fails unless a reading arrives within `SILENT_MS`. */
  #expect() {
    clearTimeout(this.#deadline);
    const armed = Date.now();
    this.#deadline = setTimeout(() => {
      // A timer this late slept with the computer, and the window gets the time again to answer.
      if (Date.now() - armed > SILENT_MS + LATE_MS) this.#expect();
      else this.#fail();
    }, SILENT_MS);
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

  #fail() {
    if (this.#disposed) return;
    this.dispose();
    this.#want(false);
    this.#events.onError();
  }

  #receive(event: PlayerEvent) {
    if (this.#disposed) return;
    if (event.kind === "closed") {
      // Closed before its first reading as after: it waits for Play, which opens it again.
      this.#open = false;
      clearTimeout(this.#deadline);
      clearInterval(this.#tick);
      this.#clock.setMoving(false);
      this.#want(false);
      return;
    }
    this.#expect();
    if (event.kind === "advert") {
      // The video waits for the advert, whose own time is not the video's.
      this.#clock.setMoving(false);
      if (this.#open) this.#events.onTime(this.position);
      return;
    }
    if (event.refused) {
      this.#fail();
      return;
    }
    const seconds = event.seconds ?? 0;
    if (!this.#open) {
      // The window starts as the page left it, so it takes what the player asked for meanwhile.
      this.#open = true;
      if (this.#volume) this.#control({ kind: "volume", ...this.#volume });
      if (this.#rate !== 1) this.#control({ kind: "rate", rate: this.#rate });
      // A window that did not start on its own may start when told.
      if (this.#playing !== event.playing)
        this.#control({ kind: this.#playing ? "play" : "pause" });
      if (!this.#live && Math.abs(seconds - this.position) > 1)
        this.#control({ kind: "seek", seconds: this.#clock.seek(this.position) });
      else this.#clock.report(seconds);
      clearInterval(this.#tick);
      this.#tick = setInterval(() => {
        if (this.#clock.moving) this.#events.onTime(this.position);
      }, TICK_MS);
    } else {
      this.#clock.report(seconds);
    }
    if (event.length !== null && this.#clock.setLength(event.length))
      this.#events.onLength(event.length);
    this.#clock.setMoving(event.playing);
    // The person can also play or pause in the window itself.
    const settled = performance.now() - this.#commandedAt > SETTLE_MS;
    if (settled && event.playing !== this.#playing && !event.ended) this.#want(event.playing);
    if (!event.playing) this.#events.onTime(this.position);
    // An end read before a seek caught up is stale, and the next reading tells again.
    if (event.ended && !this.#ended && !this.#clock.settling) {
      this.#ended = true;
      this.#want(false);
      this.#events.onEnded();
    }
  }
}
