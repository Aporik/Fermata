/** Online playback beyond the public embed. */
export interface OnlineSource {
  /** Opens the video on YouTube in the browser. */
  browse(video: string): Promise<void>;
}
