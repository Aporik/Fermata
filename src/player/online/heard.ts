/** Seconds each online video's player reported, until Fermata quits. */
const heard = new Map<string, number>();

export function hear(video: string, seconds: number) {
  if (seconds > 0) heard.set(video, seconds);
}

/** Seconds `video`'s player last reported, 0 before it played. */
export function heardLength(video: string): number {
  return heard.get(video) ?? 0;
}
