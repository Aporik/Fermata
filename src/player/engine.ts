/** In pixels, as the picture shows. */
export interface PictureSize {
  width: number;
  height: number;
}

/** What an engine tells the player about the media it plays. */
export interface EngineEvents {
  /** Seconds on the engine's bar, as playback moves or after a seek. */
  onTime: (seconds: number) => void;
  /** Seconds of the media, once known. */
  onLength: (seconds: number) => void;
  /**
   * The element that shows the picture now, once its size is known, or `undefined` where it has
   * none. An embed never tells.
   */
  onPicture?: (picture: HTMLVideoElement | undefined) => void;
  onPlaying: (playing: boolean) => void;
  /** Whether playback stands still for data. An embed shows this itself. */
  onWaiting?: (waiting: boolean) => void;
  /** During a drag, `picture` shows the frame at `seconds` of its file. */
  onScrubbed?: (picture: HTMLVideoElement, seconds: number) => void;
  /** The media played to its end. */
  onEnded: () => void;
  /** The media is a broadcast that does not air yet. */
  onWaitingRoom?: () => void;
  /** The media cannot play. */
  onError: () => void;
}

/** Plays one medium on a bar of seconds: saved files or an embed. */
export interface Engine {
  /** Seconds on the bar now, ahead of the last `onTime` while keys are pressed in a row. */
  readonly position: number;
  /** A PNG of the frame that shows now, at the source's size. `undefined` while none shows. */
  frame?(): Promise<Blob> | undefined;
  play(): void;
  pause(): void;
  seek(seconds: number): void;
  /**
   * Shows `seconds` without playing on, while the person drags. The next `seek` goes on as
   * before. Without it, only the end of a drag seeks.
   */
  scrub?(seconds: number): void;
  /** `volume` from 0 to 1. */
  setVolume(volume: number, muted: boolean): void;
  setRate(rate: number): void;
  /** What turns a loud item down, at most 1. Online players set their own level. */
  setGain?(gain: number): void;
  dispose(): void;
}

/** Seconds a playing engine has moved since `at`, by the clock, to fill the gaps between reports. */
export function since(at: number, rate: number) {
  return ((performance.now() - at) / 1000) * rate;
}
