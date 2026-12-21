/** A moment of a saved file. */
export interface Place {
  src: string;
  /** Seconds into the file. */
  at: number;
}

/** The box a scene fits in, in CSS pixels. */
const WIDTH = 160;
const HEIGHT = 90;
/** Scenes kept, the least recently shown dropped first. One holds 58 KB, or 230 KB at 200%. */
const KEPT = 240;

/** Scenes found since the launch. A version's file never changes. */
const kept = new Map<string, ImageBitmap>();

function recall(key: string): ImageBitmap | undefined {
  const scene = kept.get(key);
  if (!scene) return undefined;
  kept.delete(key);
  kept.set(key, scene);
  return scene;
}

function keep(key: string, scene: ImageBitmap) {
  kept.get(key)?.close();
  kept.delete(key);
  kept.set(key, scene);
  for (const [oldest, dropped] of kept) {
    if (kept.size <= KEPT) break;
    kept.delete(oldest);
    dropped.close();
  }
}

/** Places this near each other share a scene, so a passing pointer asks for few of them. */
function sharedStart(at: number, length: number): number {
  const step = Math.min(Math.max(length / 600, 0.5), 5);
  return Math.max(Math.min(Math.round(at / step) * step, length - 0.1), 0);
}

const keyOf = (src: string, start: number) => `${src}|${start}`;

/** The frame usually follows `seeked` within a few ms, but can also come just before it. */
const FRAME_MS = 100;

/** Seeks `video` and waits for the frame there. */
async function seekFrame(video: HTMLVideoElement, seconds: number) {
  const seeked = new Promise((resolve) =>
    video.addEventListener("seeked", resolve, { once: true }),
  );
  video.currentTime = seconds;
  await seeked;
  // Asked for before the first seek, WebView2 reads all of the file up to that place instead of
  // looking it up in the file's index, which takes minutes in a long one.
  await new Promise<void>((resolve) => {
    const shown = video.requestVideoFrameCallback(() => resolve());
    setTimeout(() => {
      video.cancelVideoFrameCallback(shown);
      resolve();
    }, FRAME_MS);
  });
}

/** The frame `video` shows now. It is read before this returns. */
function copyFrame(video: HTMLVideoElement): Promise<ImageBitmap> {
  const { videoWidth: width, videoHeight: height } = video;
  const scale = Math.min(WIDTH / width, HEIGHT / height) * devicePixelRatio;
  return createImageBitmap(video, {
    resizeWidth: Math.max(Math.round(width * scale), 1),
    resizeHeight: Math.max(Math.round(height * scale), 1),
    resizeQuality: "medium",
  });
}

/**
 * Shows the scene at a place of a saved file on `canvas`, without touching the video that plays.
 * It seeks a silent video of its own, one place at a time, and goes on with the last one asked for.
 * Until that is found, the scene before it stays.
 */
export class Scenes {
  readonly canvas = document.createElement("canvas");
  #video: HTMLVideoElement | undefined;
  #src: string | undefined;
  #wanted: Place | undefined;
  /** The drag shows the wanted place in the player itself, so this video leaves the disk alone. */
  #resting = false;
  /** Where its video is seeking, until the scene there is copied. */
  #finding: number | undefined;
  /** The scene on the canvas. */
  #shown: string | undefined;
  /** Grows with each scene shown or taken, so a slow copy never covers a newer scene. */
  #turn = 0;

  constructor() {
    this.canvas.hidden = true;
  }

  /** Shows `place`, or nothing. While `resting`, only a scene already found or given to `take`. */
  look(place: Place | undefined, resting = false) {
    this.#wanted = place;
    this.#resting = resting;
    if (place) this.#step();
    else this.#clear();
  }

  /** Shows the frame at `seconds` that the player's own `video` shows while the person drags. */
  take(video: HTMLVideoElement, seconds: number) {
    const src = video.getAttribute("src");
    if (!src || !video.videoWidth || !Number.isFinite(video.duration)) return;
    const key = keyOf(src, sharedStart(seconds, video.duration));
    const turn = ++this.#turn;
    copyFrame(video).then(
      (scene) => {
        keep(key, scene);
        const wanted = this.#wanted;
        // A frame the drag has left can come after a kept scene of where it is now.
        if (this.#turn !== turn || wanted?.src !== src || this.#isShown(wanted, video)) return;
        this.#draw(key, scene);
      },
      () => undefined,
    );
  }

  /** Lets go of the file. */
  close() {
    this.#wanted = undefined;
    this.#clear();
    this.#open(undefined);
    this.#video = undefined;
  }

  #clear() {
    this.canvas.hidden = true;
    this.#shown = undefined;
    this.#turn += 1;
  }

  #step() {
    const wanted = this.#wanted;
    if (!wanted) return;
    if (this.#src !== wanted.src) {
      if (this.#resting) {
        // The scene of another file is none of this one, which may hold no picture to follow it.
        if (!this.#shown?.startsWith(`${wanted.src}|`)) this.#clear();
        return;
      }
      this.#open(wanted.src);
    }
    const video = this.#video;
    if (!video || video.error || video.readyState === 0) return;
    // A file of sound alone has none.
    if (!video.videoWidth || !Number.isFinite(video.duration)) return this.#clear();
    const start = sharedStart(wanted.at, video.duration);
    const key = keyOf(wanted.src, start);
    const found = recall(key);
    if (found) return this.#draw(key, found);
    if (this.#finding !== undefined || this.#resting) return;
    void this.#find(video, wanted.src, start);
  }

  #open(src: string | undefined) {
    this.#src = src;
    this.#finding = undefined;
    this.#video ??= src === undefined ? undefined : this.#create();
    if (!this.#video) return;
    if (src !== undefined) {
      this.#video.src = src;
      return;
    }
    // Lets the webview release the file and its buffers.
    this.#video.removeAttribute("src");
    this.#video.load();
  }

  #create(): HTMLVideoElement {
    const video = document.createElement("video");
    video.muted = true;
    video.preload = "metadata";
    video.crossOrigin = "anonymous";
    video.addEventListener("loadedmetadata", () => this.#step());
    video.addEventListener("error", () => this.#clear());
    return video;
  }

  async #find(video: HTMLVideoElement, src: string, start: number) {
    this.#finding = start;
    await seekFrame(video, start);
    // Another file took its place.
    if (this.#src !== src || this.#finding !== start) return;
    const key = keyOf(src, start);
    // Without this scene the one before it stays, until the pointer asks again.
    const scene = await copyFrame(video).catch(() => undefined);
    if (scene) keep(key, scene);
    if (this.#src !== src || this.#finding !== start) return;
    this.#finding = undefined;
    if (!scene) return;
    // Behind a pointer that moved on it still tells more than the scene before it.
    if (this.#wanted && !this.#resting && !this.#isShown(this.#wanted, video))
      this.#draw(key, scene);
    this.#step();
  }

  #isShown(place: Place, video: HTMLVideoElement): boolean {
    return this.#shown === keyOf(place.src, sharedStart(place.at, video.duration));
  }

  #draw(key: string, scene: ImageBitmap) {
    this.#turn += 1;
    this.#shown = key;
    const { canvas } = this;
    canvas.width = scene.width;
    canvas.height = scene.height;
    canvas.style.width = `${scene.width / devicePixelRatio}px`;
    canvas.style.height = `${scene.height / devicePixelRatio}px`;
    canvas.getContext("2d")?.drawImage(scene, 0, 0);
    canvas.hidden = false;
  }
}
