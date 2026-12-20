import { createEffect, createSignal } from "solid-js";
import type { CaptionCue, ItemId, VersionId } from "../../desktop/bindings";
import type { Clock } from "../setlists/source";
import type { TranscriptSource } from "./source";

/** A reader choice never interrupts captions. Discard late replies after a clock switch. */
export function createCaptions(
  request: () => { item: ItemId; clock: Clock; alone: VersionId | null; changes: number },
  source: Pick<TranscriptSource, "captions">,
) {
  const [cues, setCues] = createSignal<CaptionCue[]>([]);
  let previous: ReturnType<typeof request> | undefined;
  createEffect(request, (next) => {
    const { item, clock, alone } = next;
    if (previous?.item !== item || previous.clock.on !== clock.on || previous.alone !== alone)
      setCues([]);
    previous = next;
    let current = true;
    void source.captions(item, clock, alone).then(
      (found) => {
        if (current) setCues(found);
      },
      () => {
        if (current) setCues([]);
      },
    );
    return () => {
      current = false;
    };
  });
  return cues;
}

/** Rows arrive by start. Index cumulative ends so a seek can find even a long
 * cue underneath several shorter ones without walking from the beginning. */
export function captionTrack(cues: CaptionCue[] | undefined, elsewhere: boolean) {
  if (elsewhere || !cues?.length) return undefined;
  let latest = 0;
  const ends = cues.map((cue) => (latest = Math.max(latest, cue.end ?? 0)));
  return (seconds: number) => {
    let low = 0;
    let high = ends.length;
    while (low < high) {
      const mid = Math.floor((low + high) / 2);
      if (ends[mid] <= seconds) low = mid + 1;
      else high = mid;
    }
    const lines = [];
    for (let i = low; i < cues.length; i++) {
      const cue = cues[i];
      if (cue.start == null || cue.start > seconds) break;
      if (cue.end != null && seconds < cue.end) lines.push(cue.text);
    }
    return lines.join("\n");
  };
}
