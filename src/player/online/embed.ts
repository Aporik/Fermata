import { type Engine, type EngineEvents, since } from "../engine";

/** The privacy-enhanced embed, which stores no cookies until the video plays. */
const EMBED_ORIGIN = "https://www.youtube-nocookie.com";
/** An embed that has not answered by then counts as failed. */
const READY_WITHIN_MS = 15_000;
/** How often the player hears where the embed is, between its own reports. */
const TICK_MS = 250;

/** YouTube's player states. */
const State = { ended: 0, playing: 1, paused: 2, buffering: 3 } as const;

/**
 * Plays a YouTube video in the public embed, which the window's own WebView2 profile keeps
 * signed out. Speaks the embed's message protocol, so no YouTube script runs in Fermata's page.
 */
export class Embed implements Engine {
  readonly #frame: HTMLIFrameElement;
  readonly #events: EngineEvents;
  /** Commands sent before the embed answered, in order. */
  #waiting: { func: string; args: unknown[] }[] = [];
  #ready = false;
  #playing = false;
  #ended = false;
  #reported = 0;
  #reportedAt = performance.now();
  #state: number = -1;
  #rate = 1;
  #length = 0;
  readonly #listen: (event: MessageEvent) => void;
  readonly #hello: ReturnType<typeof setInterval>;
  readonly #deadline: ReturnType<typeof setTimeout>;
  #tick: ReturnType<typeof setInterval> | undefined;

  constructor(
    host: HTMLElement,
    frameClass: string,
    video: string,
    start: number,
    events: EngineEvents,
  ) {
    this.#events = events;
    this.#reported = Math.max(start, 0);
    const query = new URLSearchParams({
      enablejsapi: "1",
      controls: "0",
      disablekb: "1",
      fs: "0",
      rel: "0",
      playsinline: "1",
      iv_load_policy: "3",
      autoplay: "1",
      origin: location.origin,
      start: String(Math.floor(this.#reported)),
    });
    const frame = document.createElement("iframe");
    frame.className = frameClass;
    frame.src = `${EMBED_ORIGIN}/embed/${encodeURIComponent(video)}?${query}`;
    frame.allow = "autoplay; encrypted-media";
    frame.referrerPolicy = "strict-origin-when-cross-origin";
    // The player's own surface takes the pointer.
    frame.tabIndex = -1;
    frame.title = "YouTube";
    this.#frame = frame;
    this.#listen = (event) => this.#receive(event);
    addEventListener("message", this.#listen);
    host.append(frame);
    this.#playing = true;
    events.onPlaying(true);
    // The embed answers only once it hears from the page, which it may not on its first load.
    this.#hello = setInterval(() => this.#post({ event: "listening" }), TICK_MS);
    this.#deadline = setTimeout(() => {
      if (!this.#ready) this.#fail();
    }, READY_WITHIN_MS);
    this.#seekOnReady(this.#reported);
  }

  get position(): number {
    const moving = this.#state === State.playing && this.#playing;
    const position = this.#reported + (moving ? since(this.#reportedAt, this.#rate) : 0);
    return this.#length > 0 ? Math.min(position, this.#length) : position;
  }

  play() {
    this.#ended = false;
    this.#want(true);
    this.#command("playVideo");
  }

  pause() {
    this.#want(false);
    this.#command("pauseVideo");
  }

  seek(seconds: number) {
    const target = Math.max(seconds, 0);
    this.#ended = false;
    this.#report(target);
    this.#command("seekTo", target, true);
    this.#events.onTime(target);
  }

  setVolume(volume: number, muted: boolean) {
    this.#command("setVolume", Math.round(volume * 100));
    this.#command(muted ? "mute" : "unMute");
  }

  setRate(rate: number) {
    this.#report(this.position);
    this.#rate = rate;
    this.#command("setPlaybackRate", rate);
  }

  // YouTube sets the embed's level itself.
  setGain() {}

  dispose() {
    removeEventListener("message", this.#listen);
    clearInterval(this.#hello);
    clearInterval(this.#tick);
    clearTimeout(this.#deadline);
    this.#frame.remove();
  }

  #seekOnReady(seconds: number) {
    // `start` takes whole seconds only.
    if (seconds % 1 !== 0) this.#command("seekTo", seconds, true);
  }

  #want(playing: boolean) {
    if (this.#playing === playing) return;
    this.#playing = playing;
    this.#events.onPlaying(playing);
    this.#run();
  }

  #run() {
    clearInterval(this.#tick);
    if (this.#playing) this.#tick = setInterval(() => this.#events.onTime(this.position), TICK_MS);
  }

  #report(seconds: number) {
    this.#reported = seconds;
    this.#reportedAt = performance.now();
  }

  #command(func: string, ...args: unknown[]) {
    if (!this.#ready) {
      this.#waiting.push({ func, args });
      return;
    }
    this.#post({ event: "command", func, args });
  }

  #post(message: Record<string, unknown>) {
    this.#frame.contentWindow?.postMessage(
      JSON.stringify({ ...message, id: 1, channel: "widget" }),
      EMBED_ORIGIN,
    );
  }

  #fail() {
    this.dispose();
    this.#want(false);
    this.#events.onError();
  }

  #receive(event: MessageEvent) {
    if (event.origin !== EMBED_ORIGIN || event.source !== this.#frame.contentWindow) return;
    const message = parse(event.data);
    if (!message) return;
    switch (message.event) {
      case "onReady": {
        if (this.#ready) return;
        this.#ready = true;
        clearInterval(this.#hello);
        clearTimeout(this.#deadline);
        const waiting = this.#waiting;
        this.#waiting = [];
        for (const { func, args } of waiting) this.#post({ event: "command", func, args });
        if (!this.#playing) this.#post({ event: "command", func: "pauseVideo", args: [] });
        this.#run();
        return;
      }
      case "onError":
        this.#fail();
        return;
      case "onStateChange":
        if (typeof message.info === "number") this.#state = message.info;
        if (message.info === State.ended) this.#end();
        return;
      case "infoDelivery":
      case "initialDelivery": {
        const info = message.info;
        if (!info || typeof info !== "object") return;
        if ("duration" in info && typeof info.duration === "number" && info.duration > 0) {
          if (info.duration !== this.#length) this.#events.onLength(info.duration);
          this.#length = info.duration;
        }
        if ("playerState" in info && typeof info.playerState === "number") {
          this.#state = info.playerState;
          if (info.playerState === State.ended) this.#end();
        }
        if ("currentTime" in info && typeof info.currentTime === "number") {
          this.#report(info.currentTime);
          if (!this.#playing) this.#events.onTime(info.currentTime);
        }
        return;
      }
    }
  }

  #end() {
    if (this.#ended) return;
    this.#ended = true;
    this.#want(false);
    this.#events.onTime(this.position);
    this.#events.onEnded();
  }
}

/** The embed's messages are JSON text. */
function parse(data: unknown): { event: string; info?: unknown } | undefined {
  if (typeof data !== "string") return undefined;
  try {
    const value: unknown = JSON.parse(data);
    if (value && typeof value === "object" && "event" in value && typeof value.event === "string")
      return { event: value.event, info: "info" in value ? value.info : undefined };
  } catch {
    // Another frame's message.
  }
  return undefined;
}
