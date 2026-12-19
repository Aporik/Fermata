import type { PlayerCommand, PlayerEvent } from "../../desktop/bindings";

/** Online playback beyond the public embed. */
export interface OnlineSource {
  /** The `youtube` profile holds a signed-in session, which the signed-in window plays with. */
  signedIn(): Promise<boolean>;
  /** Plays `video` from `start` in the signed-in window, which reports to `onEvent`. */
  open(
    video: string,
    start: number,
    title: string,
    onEvent: (event: PlayerEvent) => void,
  ): Promise<void>;
  control(command: PlayerCommand): Promise<void>;
  close(): Promise<void>;
}
