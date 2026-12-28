import type { Engine, EngineEvents } from "../engine";
import { pngOf } from "./png";
import { LIVE_EDGE, Reported, SETTLE_MS } from "./reported";

/** The privacy-enhanced embed, which stores no cookies until the video plays. */
const EMBED_ORIGIN = "https://www.youtube-nocookie.com";
/** An embed that has not answered by then counts as failed. */
const READY_WITHIN_MS = 15_000;
/** An embed that answered but has not played by then while asked to counts as failed. */
const PLAYS_WITHIN_MS = 15_000;
/** An embed that has not sent its frame by then does not. */
const FRAME_WITHIN_MS = 5_000;
/** How often the player hears where the embed is, between its own reports. */
const TICK_MS = 250;

/** YouTube's player states. */
const State = { ended: 0, playing: 1, paused: 2, buffering: 3 } as const;

type EmbedEvents = EngineEvents & {
  onRate: (rate: number) => void;
  /** What the embed says it plays, once it knows. */
  onVideo?: (video: { title: string; live: boolean }) => void;
};

/**
 * Plays a YouTube video in the public embed, which the window's own WebView2 profile keeps
 * signed out. Speaks the embed's message protocol, so no YouTube script runs in Fermata's page.
 */
export class Embed implements Engine {
  readonly #frame: HTMLIFrameElement;
  readonly #events: EmbedEvents;
  readonly #clock: Reported;
  /** Airs now, so playing after a pause goes to the live edge. */
  #live: boolean;
  /** Shows the waiting room of a broadcast that does not air yet, which never plays. */
  #upcoming = false;
  #start: number;
  /** Commands sent before the embed answered, in order. */
  #waiting: { func: string; args: unknown[] }[] = [];
  #ready = false;
  /** What the person asked for. */
  #playing = false;
  /** The embed has played since it answered. */
  #started = false;
  #ended = false;
  #pendingEnd = false;
  #deferEndUntil = 0;
  #disposed = false;
  #state: number = -1;
  #frameId = 0;
  readonly #listen: (event: MessageEvent) => void;
  readonly #hello: ReturnType<typeof setInterval>;
  #deadline: ReturnType<typeof setTimeout> | undefined;
  #tick: ReturnType<typeof setInterval> | undefined;

  /**
   * Starts at `start`. Without one, a broadcast that airs starts at its live edge and any other
   * video at its beginning.
   */
  constructor(
    host: HTMLElement,
    frameClass: string,
    video: string,
    start: number | undefined,
    events: EmbedEvents,
    options: { live?: boolean; muted?: boolean } = {},
  ) {
    this.#events = events;
    this.#live = options.live ?? false;
    this.#clock = new Reported(start ?? 0);
    this.#start = this.#clock.position;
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
    });
    // Commands wait for the embed, which would sound until then.
    if (options.muted) query.set("mute", "1");
    // A start would put a broadcast that long before its live edge.
    if (start !== undefined) query.set("start", String(Math.floor(this.#clock.position)));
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
    this.#watch();
    // `start` takes whole seconds only.
    const position = this.#clock.position;
    if (position % 1 !== 0) this.#command("seekTo", position, true);
  }

  get position(): number {
    // An embed can report zero before it plays.
    return this.#started ? this.#clock.position : this.#start;
  }

  /** `src-tauri/src/embed_frame.rs` answers inside the embed, whose video this page cannot draw. */
  frame(): Promise<Blob> | undefined {
    const embed = this.#frame.contentWindow;
    if (!this.#started || !embed) return undefined;
    const id = ++this.#frameId;
    return new Promise<unknown>((resolve) => {
      const settle = (png?: unknown) => {
        removeEventListener("message", listen);
        clearTimeout(deadline);
        resolve(png);
      };
      const listen = ({ source, origin, data }: MessageEvent<unknown>) => {
        if (source !== embed || origin !== EMBED_ORIGIN) return;
        if (!data || typeof data !== "object" || !("fermata" in data && "id" in data)) return;
        if (data.fermata !== "frame" || data.id !== id) return;
        settle("png" in data ? data.png : undefined);
      };
      const deadline = setTimeout(settle, FRAME_WITHIN_MS);
      addEventListener("message", listen);
      embed.postMessage({ fermata: "frame", id }, EMBED_ORIGIN);
    }).then(pngOf);
  }

  play() {
    this.#ended = false;
    this.#pendingEnd = false;
    // A paused broadcast goes on from where it stopped, behind the chat.
    if (this.#live && !this.#playing) this.#command("seekTo", LIVE_EDGE, true);
    this.#want(true);
    this.#command("playVideo");
  }

  /** Moves a broadcast that a start put behind its live edge to the edge. */
  goLive() {
    // The first play would correct back to the start.
    this.#start = 0;
    this.#command("seekTo", LIVE_EDGE, true);
  }

  pause() {
    this.#want(false);
    this.#command("pauseVideo");
  }

  seek(seconds: number) {
    this.#ended = false;
    this.#pendingEnd = false;
    const target = this.#clock.seek(seconds);
    this.#deferEndUntil = performance.now() + SETTLE_MS;
    if (!this.#started) this.#start = target;
    this.#command("seekTo", target, true);
    this.#events.onTime(target);
  }

  setVolume(volume: number, muted: boolean) {
    this.#command("setVolume", Math.round(volume * 100));
    this.#command(muted ? "mute" : "unMute");
  }

  setRate(rate: number) {
    this.#command("setPlaybackRate", rate);
  }

  dispose() {
    this.#disposed = true;
    removeEventListener("message", this.#listen);
    clearInterval(this.#hello);
    clearInterval(this.#tick);
    clearTimeout(this.#deadline);
    this.#frame.remove();
  }

  /** Fails an embed that does not answer, or that answered and does not play while asked to. */
  #watch() {
    clearTimeout(this.#deadline);
    if (this.#ready && (this.#started || !this.#playing || this.#upcoming)) return;
    this.#deadline = setTimeout(
      () => this.#fail(),
      this.#ready ? PLAYS_WITHIN_MS : READY_WITHIN_MS,
    );
  }

  #want(playing: boolean) {
    if (this.#playing === playing) return;
    this.#playing = playing;
    this.#events.onPlaying(playing);
    this.#move();
    if (this.#ready) this.#watch();
    this.#run();
  }

  /** A state the embed reports. An end reported before a seek caught up is stale. */
  #onState(state: number) {
    this.#state = state;
    this.#move();
    if (state === State.playing && !this.#started) {
      this.#started = true;
      this.#watch();
      // The first load can land on an earlier keyframe. Seek once with the video buffered.
      if (this.#playing && this.position < this.#start) this.seek(this.#start);
    }
    // Near the end, YouTube can echo the target with an end before playback resumes.
    if (state === State.playing && !this.#clock.settling) this.#deferEndUntil = 0;
    this.#pendingEnd = state === State.ended && performance.now() < this.#deferEndUntil;
    if (state === State.ended && !this.#pendingEnd) this.#end();
  }

  #move() {
    this.#clock.setMoving(this.#state === State.playing && this.#playing);
  }

  #run() {
    clearInterval(this.#tick);
    if (!this.#playing) return;
    this.#tick = setInterval(() => {
      // A seek into the last second can produce just one end and no further reports.
      if (this.#pendingEnd && performance.now() >= this.#deferEndUntil) this.#end();
      else this.#events.onTime(this.position);
    }, TICK_MS);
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
    if (this.#disposed) return;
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
        const waiting = this.#waiting;
        this.#waiting = [];
        for (const { func, args } of waiting) this.#post({ event: "command", func, args });
        if (!this.#playing) this.#post({ event: "command", func: "pauseVideo", args: [] });
        this.#watch();
        this.#run();
        return;
      }
      case "onError":
        this.#fail();
        return;
      case "onStateChange":
        if (typeof message.info === "number") this.#onState(message.info);
        return;
      case "infoDelivery":
      case "initialDelivery": {
        const info = message.info;
        if (!info || typeof info !== "object") return;
        // YouTube can cap the requested speed. Use the rate it actually plays at.
        if (
          "playbackRate" in info &&
          typeof info.playbackRate === "number" &&
          info.playbackRate > 0
        ) {
          this.#clock.setRate(info.playbackRate);
          this.#events.onRate(info.playbackRate);
        }
        // Before the length, which listeners ignore for a broadcast.
        if ("videoData" in info) this.#onVideo(info.videoData);
        if ("duration" in info && typeof info.duration === "number") {
          if (this.#clock.setLength(info.duration)) this.#events.onLength(info.duration);
        }
        // Before the state, so a report that catches up with a seek lets its end through.
        if ("currentTime" in info && typeof info.currentTime === "number") {
          if (this.#clock.report(info.currentTime) && !this.#playing)
            this.#events.onTime(this.position);
        }
        if ("playerState" in info && typeof info.playerState === "number")
          this.#onState(info.playerState);
        return;
      }
    }
  }

  #onVideo(data: unknown) {
    if (!data || typeof data !== "object") return;
    if (!("title" in data) || typeof data.title !== "string" || !data.title) return;
    if ("isLive" in data && typeof data.isLive === "boolean") this.#live = data.isLive;
    // YouTube calls a waiting room live too, but only an airing broadcast has a stream.
    const upcoming = this.#live && "isManifestless" in data && data.isManifestless === false;
    if (upcoming !== this.#upcoming) {
      this.#upcoming = upcoming;
      if (this.#ready) this.#watch();
    }
    this.#events.onVideo?.({ title: data.title, live: this.#live });
  }

  #end() {
    if (this.#ended) return;
    this.#pendingEnd = false;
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
