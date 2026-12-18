/** A stretch of the player's bar and the files that play it. */
export interface Piece {
  /** Seconds on the bar. The last piece of a lone file ends at `Infinity`. */
  start: number;
  end: number;
  /** The file whose picture plays, and whose sound too unless `sound` names another. */
  picture: string;
  /** Seconds into `picture` at `start`. */
  at: number;
  /** A file whose sound plays over the picture, and its seconds at `start`. */
  sound?: { src: string; at: number };
}

export interface DeckEvents {
  /** Seconds on the bar, as playback moves or after a seek. */
  onTime: (seconds: number) => void;
  /** Seconds of a lone file, once its element knows them. */
  onLength: (seconds: number) => void;
  onPlaying: (playing: boolean) => void;
  onError: () => void;
}

/** Later than this on the sound's own clock, the sound is put back under the picture. */
const DRIFT = 0.25;
/** A file that goes on within this many seconds of where the next piece starts plays on. */
const FLOWS = 0.05;

/**
 * Plays a bar of pieces in `<video>` elements it keeps in `host`: the current piece's files, and
 * the next piece's, already cued so a switch shows at once.
 */
export class Deck {
  readonly #host: HTMLElement;
  readonly #events: DeckEvents;
  readonly #elements = new Map<string, HTMLVideoElement>();
  readonly #class: string;
  #pieces: Piece[] = [];
  #index = 0;
  /** What the person asked for. The elements follow it. */
  #playing = false;
  #ended = false;
  #volume = 1;
  #muted = false;
  /** Per file, what turns a loud file down. */
  #gains = new Map<string, number>();
  #rate = 1;
  #frame = 0;

  constructor(host: HTMLElement, videoClass: string, events: DeckEvents) {
    this.#host = host;
    this.#class = videoClass;
    this.#events = events;
  }

  /** Starts `pieces` playing at `start` on the bar, or from the first. */
  load(pieces: Piece[], start?: number) {
    for (const src of this.#elements.keys()) this.#drop(src);
    this.#pieces = pieces;
    this.#ended = false;
    this.#playing = pieces.length > 0;
    this.#events.onPlaying(this.#playing);
    const first = pieces[0];
    if (!first) return;
    if (start === undefined) this.#enter(0, first.start);
    else this.seek(start);
  }

  /** The element that shows the picture now. */
  get picture(): HTMLVideoElement | undefined {
    const piece = this.#pieces[this.#index];
    return piece && this.#elements.get(piece.picture);
  }

  get position(): number {
    const piece = this.#pieces[this.#index];
    const element = piece && this.#elements.get(piece.picture);
    if (!piece || !element) return 0;
    const playing = piece.start + element.currentTime - piece.at;
    // A lone file's piece ends where its element does.
    const end = Number.isFinite(piece.end) ? piece.end : playing;
    return this.#ended ? end : Math.min(Math.max(playing, piece.start), end);
  }

  play() {
    const first = this.#pieces[0];
    if (!first) return;
    if (this.#ended) {
      this.#ended = false;
      this.#enter(0, first.start);
    }
    this.#want(true);
  }

  pause() {
    this.#want(false);
  }

  /** Moves to `seconds` on the bar, or the next piece after it when nothing plays there. */
  seek(seconds: number) {
    const last = this.#pieces.at(-1);
    if (!last || !Number.isFinite(seconds)) return;
    let index = this.#pieces.findIndex((piece) => piece.end > seconds);
    if (index < 0) {
      // Past the end: show the last frame, ended.
      index = this.#pieces.length - 1;
      seconds = Math.min(seconds, last.end);
    }
    this.#ended = false;
    this.#enter(index, Math.max(seconds, this.#pieces[index].start));
  }

  setVolume(volume: number, muted: boolean) {
    this.#volume = volume;
    this.#muted = muted;
    this.#level();
  }

  /** Turns each file in `gains` down by its factor, on top of the person's volume. */
  setGains(gains: Map<string, number>) {
    this.#gains = gains;
    this.#level();
  }

  setRate(rate: number) {
    this.#rate = rate;
    for (const element of this.#elements.values()) {
      element.defaultPlaybackRate = rate;
      element.playbackRate = rate;
    }
  }

  dispose() {
    cancelAnimationFrame(this.#frame);
    for (const src of this.#elements.keys()) this.#drop(src);
    this.#pieces = [];
  }

  #want(playing: boolean) {
    if (this.#playing !== playing) {
      this.#playing = playing;
      this.#events.onPlaying(playing);
    }
    this.#run();
  }

  /** Starts or stops the elements of the current piece as the person asked. */
  #run() {
    const piece = this.#pieces[this.#index];
    if (!piece) return;
    const active = files(piece);
    for (const [src, element] of this.#elements) {
      if (this.#playing && !this.#ended && active.has(src)) {
        element.play().catch((error: unknown) => {
          // The webview refused, as autoplay can. A pause or a new source also rejects a play
          // still starting, which the person did not ask to stop.
          const refused = error instanceof DOMException && error.name === "NotAllowedError";
          if (refused && this.#isPicture(element)) this.#want(false);
        });
      } else if (!element.paused) {
        element.pause();
      }
    }
    cancelAnimationFrame(this.#frame);
    if (this.#playing && !this.#ended) this.#frame = requestAnimationFrame(() => this.#tick());
  }

  /** Watches for the piece's end more often than `timeupdate` does. */
  #tick() {
    this.#follow();
    if (this.#playing && !this.#ended) this.#frame = requestAnimationFrame(() => this.#tick());
  }

  /** Moves on at the piece's end, and keeps a sound over the picture in step with it. */
  #follow() {
    const piece = this.#pieces[this.#index];
    if (!piece || this.#ended) return;
    const position = this.position;
    if (position >= piece.end) {
      this.#advance();
      return;
    }
    const sound = piece.sound && this.#elements.get(piece.sound.src);
    if (piece.sound && sound && sound.readyState > 0 && !sound.seeking) {
      const expected = piece.sound.at + position - piece.start;
      if (Math.abs(sound.currentTime - expected) > DRIFT) sound.currentTime = expected;
    }
  }

  #advance() {
    const piece = this.#pieces[this.#index];
    const next = this.#pieces[this.#index + 1];
    if (!piece) return;
    if (!next) {
      const end = this.position;
      this.#ended = true;
      this.#want(false);
      this.#events.onTime(end);
      return;
    }
    const flows =
      next.picture === piece.picture &&
      next.start - piece.end < FLOWS &&
      Math.abs(next.at - (piece.at + piece.end - piece.start)) < FLOWS;
    if (flows) {
      // The picture plays on. Only the sound over it changes.
      this.#index += 1;
      this.#arrange();
      if (next.sound) this.#cue(next.sound.src, next.sound.at + this.position - next.start);
      this.#run();
    } else {
      this.#enter(this.#index + 1, next.start);
    }
  }

  /** Makes piece `index` current at `seconds` on the bar. */
  #enter(index: number, seconds: number) {
    const piece = this.#pieces[index];
    if (!piece) return;
    this.#index = index;
    this.#arrange();
    const offset = seconds - piece.start;
    this.#cue(piece.picture, piece.at + offset);
    if (piece.sound) this.#cue(piece.sound.src, piece.sound.at + offset);
    this.#run();
    this.#events.onTime(seconds);
  }

  #cue(src: string, seconds: number) {
    const element = this.#elements.get(src);
    const target = Math.max(seconds, 0);
    // Before its metadata, the element keeps this as where it starts. A seek to where it already
    // is would still stall it.
    if (element && Math.abs(element.currentTime - target) > 0.001) element.currentTime = target;
  }

  /** Keeps elements for the current and the next piece only, and shows the current picture. */
  #arrange() {
    const piece = this.#pieces[this.#index];
    const next = this.#pieces[this.#index + 1];
    if (!piece) return;
    const wanted = new Set([...files(piece), ...(next ? files(next) : [])]);
    for (const src of this.#elements.keys()) if (!wanted.has(src)) this.#drop(src);
    for (const src of wanted) {
      const element = this.#elements.get(src) ?? this.#create(src);
      element.toggleAttribute("data-shown", src === piece.picture);
    }
    this.#cueNext();
    this.#level();
  }

  /** Cues the next piece's files that the current piece does not play. */
  #cueNext() {
    const piece = this.#pieces[this.#index];
    const next = this.#pieces[this.#index + 1];
    if (!piece || !next) return;
    const playing = files(piece);
    if (!playing.has(next.picture)) this.#cue(next.picture, next.at);
    if (next.sound && !playing.has(next.sound.src)) this.#cue(next.sound.src, next.sound.at);
  }

  /** The person's volume on the file that sounds now. Every other file is silent. */
  #level() {
    const piece = this.#pieces[this.#index];
    const sounding = piece?.sound?.src ?? piece?.picture;
    for (const [src, element] of this.#elements) {
      // A volume above 1 throws, so a gain never turns a file up.
      element.volume = this.#volume * Math.min(this.#gains.get(src) ?? 1, 1);
      element.muted = this.#muted || src !== sounding;
    }
  }

  #create(src: string): HTMLVideoElement {
    const element = document.createElement("video");
    element.className = this.#class;
    element.preload = "auto";
    // Lets a screenshot read the frame.
    element.crossOrigin = "anonymous";
    element.defaultPlaybackRate = this.#rate;
    element.playbackRate = this.#rate;
    element.src = src;
    const isPicture = () => this.#isPicture(element);
    element.addEventListener("timeupdate", () => {
      if (!isPicture()) return;
      this.#follow();
      if (!this.#ended) this.#events.onTime(this.position);
    });
    element.addEventListener("durationchange", () => {
      const seconds = element.duration;
      if (isPicture() && Number.isFinite(seconds)) this.#events.onLength(seconds);
    });
    // Not once a switch at the piece's end already moved the element elsewhere.
    element.addEventListener("ended", () => {
      if (isPicture() && element.ended) this.#advance();
    });
    // Media keys and the system can pause or play the picture without the player.
    element.addEventListener("pause", () => {
      if (isPicture() && !element.ended && this.#playing) this.#want(false);
    });
    element.addEventListener("play", () => {
      if (isPicture() && !this.#playing) this.#want(true);
    });
    element.addEventListener("error", () => {
      if (this.#elements.get(src) === element) this.#events.onError();
    });
    this.#elements.set(src, element);
    this.#host.append(element);
    return element;
  }

  #isPicture(element: HTMLVideoElement): boolean {
    const piece = this.#pieces[this.#index];
    return piece !== undefined && this.#elements.get(piece.picture) === element;
  }

  #drop(src: string) {
    const element = this.#elements.get(src);
    if (!element) return;
    this.#elements.delete(src);
    element.pause();
    // Lets the webview release the file and its buffers.
    element.removeAttribute("src");
    element.load();
    element.remove();
  }
}

/** The files a piece plays. */
function files(piece: Piece): Set<string> {
  return new Set(piece.sound ? [piece.picture, piece.sound.src] : [piece.picture]);
}
