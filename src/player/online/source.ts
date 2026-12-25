import type { PlayerCommand, PlayerEvent } from "../../desktop/bindings";

/** Online playback beyond the public embed. */
export interface OnlineSource {
  /** The `youtube` profile holds a signed-in session, which the signed-in window plays with. */
  signedIn(): Promise<boolean>;
  /**
   * Plays `video` from `start`, or a broadcast at its live edge with `null`, in the signed-in
   * window, which reports to `onEvent`.
   */
  open(
    video: string,
    start: number | null,
    title: string,
    onEvent: (event: PlayerEvent) => void,
  ): Promise<void>;
  control(command: PlayerCommand): Promise<void>;
  /** A PNG of the frame that the window shows. Fails while it shows none. */
  frame(): Promise<Blob>;
  close(): Promise<void>;
  /** Opens the video on YouTube in the browser. */
  browse(video: string): Promise<void>;
}
