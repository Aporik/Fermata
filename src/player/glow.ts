import { keptSwitch } from "./kept-switch";
import styles from "./glow.module.css";

/** Whether the colors of the picture spill out around it. */
export const [glows, setGlows] = keptSwitch("fermata.glow");

/** The picture is copied this small, in pixels, and spread out again. */
const WIDTH = 32;
/** Free space around the copy, where the light fades out. The stylesheet has it too. */
const ROOM = 7;
/** Radii in the small picture's pixels. A CSS blur would run at the player's size every frame. */
const BLUR = { around: 2.4, bars: 3.5 };
/** A playing picture is copied at most this often. */
const EVERY_MS = 100;
/** How much of each copy a new one replaces, so that a cut fades over in about 0.2 seconds. */
const BLEND = 0.7;
/** The light waits this long for the next picture before it goes out. */
const LINGER_MS = 1_000;

function small(className: string) {
  const canvas = document.createElement("canvas");
  canvas.className = className;
  canvas.ariaHidden = "true";
  return canvas;
}

/** Where the picture shows in a box of `width` and `height`, as `object-fit: contain` puts it. */
function fit(picture: HTMLVideoElement, width: number, height: number) {
  const scale = Math.min(width / picture.videoWidth, height / picture.videoHeight);
  const shown = { width: picture.videoWidth * scale, height: picture.videoHeight * scale };
  return { left: (width - shown.width) / 2, top: (height - shown.height) / 2, ...shown };
}

/**
 * Light that spills from the edges of the playing picture, around the player and into the black
 * bars beside the picture. The stylesheet hides what the theme, a system setting or a minimized
 * window rules out, and then nothing is drawn. It outlasts a player, so its two pictures go into the
 * page in an effect. A page that is still being made would take them from the one on screen.
 */
export class Glow {
  /** Goes behind the page, over the player's place. */
  readonly around = small(styles.around);
  /** Goes into the player, behind the picture. */
  readonly bars = small(styles.bars);
  readonly #scene = document.createElement("canvas");
  readonly #resized = new ResizeObserver(() => this.#draw(1));
  #picture: HTMLVideoElement | undefined;
  /** Ends following `#picture`. */
  #leave: AbortController | undefined;
  #out: ReturnType<typeof setTimeout> | undefined;
  /** The size and place that the scene was drawn for. */
  #placed = "";

  constructor() {
    this.#resized.observe(this.around);
    this.#resized.observe(this.bars);
  }

  /** Takes its light from `picture`. Without one it goes out, unless another follows soon. */
  follow(picture: HTMLVideoElement | undefined) {
    if (picture === this.#picture) return;
    this.#leave?.abort();
    this.#picture = picture;
    clearTimeout(this.#out);
    if (!picture) {
      this.#out = setTimeout(() => {
        for (const canvas of [this.around, this.bars]) delete canvas.dataset.on;
        this.#placed = "";
      }, LINGER_MS);
      return;
    }
    const leave = new AbortController();
    this.#leave = leave;
    const { signal } = leave;
    let frame = 0;
    let rest: ReturnType<typeof setTimeout> | undefined;
    // No frame comes while playback stands still.
    const next = () => {
      frame = picture.requestVideoFrameCallback(() => {
        this.#draw(BLEND);
        rest = setTimeout(next, EVERY_MS);
      });
    };
    const start = () => {
      this.#draw(1);
      next();
    };
    // Asked for a frame before its first seek ends, a file would be read through up to there.
    if (picture.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) start();
    else picture.addEventListener("loadeddata", start, { once: true, signal });
    signal.addEventListener("abort", () => {
      picture.cancelVideoFrameCallback(frame);
      clearTimeout(rest);
    });
  }

  close() {
    this.follow(undefined);
    clearTimeout(this.#out);
    this.#resized.disconnect();
    this.around.remove();
    this.bars.remove();
  }

  #draw(blend: number) {
    const picture = this.#picture;
    if (!picture?.videoWidth || picture.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) return;
    const { clientWidth: width, clientHeight: height } = picture;
    if (!width || !height) return;
    const shown = fit(picture, width, height);
    // Fullscreen covers what lies around the player.
    const around = !document.fullscreenElement && this.around.checkVisibility();
    const barred = shown.left >= 1 || shown.top >= 1;
    const bars = barred && this.bars.checkVisibility();
    if (!barred) delete this.bars.dataset.on;
    if (!around && !bars) return;
    const scene = this.#scene;
    const context = scene.getContext("2d");
    if (!context) return;
    const scale = WIDTH / width;
    const sceneHeight = Math.min(Math.max(Math.round(height * scale), 4), 72);
    const down = sceneHeight / height;
    const placed = [width, height, shown.width, shown.height].join();
    if (placed !== this.#placed) {
      this.#placed = placed;
      // Also clears it.
      scene.width = WIDTH;
      scene.height = sceneHeight;
      blend = 1;
    }
    context.globalAlpha = blend;
    context.drawImage(
      picture,
      shown.left * scale,
      shown.top * down,
      shown.width * scale,
      shown.height * down,
    );
    if (around) this.#spread(this.around, ROOM, BLUR.around);
    if (bars) this.#spread(this.bars, 0, BLUR.bars);
  }

  /** Blurs the scene onto `canvas`, with `room` around it. */
  #spread(canvas: HTMLCanvasElement, room: number, blur: number) {
    const scene = this.#scene;
    const width = scene.width + 2 * room;
    const height = scene.height + 2 * room;
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
      canvas.style.setProperty("--rows", String(scene.height));
    }
    const context = canvas.getContext("2d");
    if (!context) return;
    context.clearRect(0, 0, width, height);
    context.filter = `blur(${blur}px)`;
    context.drawImage(scene, room, room);
    canvas.dataset.on = "";
  }
}
