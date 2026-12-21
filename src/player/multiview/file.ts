import type { Engine, EngineEvents } from "../engine";

/** Plays one saved file from `start`, without the program, pictures and loudness that Watch needs. */
export class File implements Engine {
  readonly #video = document.createElement("video");
  /** Ends the reports, since unloading the file still sends some. */
  readonly #over = new AbortController();

  constructor(host: HTMLElement, src: string, start: number, events: EngineEvents) {
    const video = this.#video;
    const { signal } = this.#over;
    video.preload = "metadata";
    video.addEventListener(
      "loadedmetadata",
      () => {
        if (start > 0) video.currentTime = start;
      },
      { signal },
    );
    video.addEventListener("timeupdate", () => events.onTime(video.currentTime), { signal });
    video.addEventListener(
      "durationchange",
      () => {
        if (Number.isFinite(video.duration)) events.onLength(video.duration);
      },
      { signal },
    );
    video.addEventListener("play", () => events.onPlaying(true), { signal });
    video.addEventListener("pause", () => events.onPlaying(false), { signal });
    video.addEventListener("ended", () => events.onEnded(), { signal });
    video.addEventListener(
      "error",
      () => {
        events.onPlaying(false);
        events.onError();
      },
      { signal },
    );
    video.src = src;
    host.append(video);
  }

  get position() {
    return this.#video.currentTime;
  }

  play() {
    void this.#video.play().catch(() => undefined);
  }

  pause() {
    this.#video.pause();
  }

  seek(seconds: number) {
    this.#video.currentTime = seconds;
  }

  setVolume(volume: number, muted: boolean) {
    this.#video.volume = volume;
    this.#video.muted = muted;
  }

  setRate(rate: number) {
    this.#video.playbackRate = rate;
  }

  dispose() {
    this.#over.abort();
    this.#video.removeAttribute("src");
    this.#video.load();
    this.#video.remove();
  }
}
