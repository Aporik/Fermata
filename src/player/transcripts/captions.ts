import { createEffect, createSignal, onSettled } from "solid-js";
import type {
  CaptionCue,
  CaptionMode,
  ItemId,
  TranslatedCaptions,
  VersionId,
} from "../../desktop/bindings";
import type { Clock } from "../setlists/source";
import type { Korean } from "../translation/translation";
import type { TranscriptSource } from "./source";

/** The original cues, and in a Korean mode the sentences that translate them. */
export type Captions = Pick<TranslatedCaptions, "cues"> & Partial<TranslatedCaptions>;

export interface CaptionLines {
  original: string;
  korean: string;
  /** The Korean's place stays free below the original, so that it moves nothing when it comes. */
  room: boolean;
}

/** A reader choice never interrupts captions. Discard late replies after a clock switch. */
export function createCaptions(
  request: () => {
    item: ItemId;
    clock: Clock;
    alone: VersionId | null;
    changes: number;
    korean: boolean;
  },
  source: Pick<TranscriptSource, "captions"> & {
    translated: (item: ItemId, clock: Clock, alone: VersionId | null) => Promise<Captions>;
    listen: (listener: (korean: Korean) => void) => () => void;
  },
) {
  const [captions, setCaptions] = createSignal<Captions>({ cues: [] });
  let previous: ReturnType<typeof request> | undefined;
  createEffect(request, (next) => {
    const { item, clock, alone, korean } = next;
    if (previous?.item !== item || previous.clock.on !== clock.on || previous.alone !== alone)
      setCaptions({ cues: [] });
    previous = next;
    let current = true;
    const read = korean
      ? source.translated(item, clock, alone)
      : source.captions(item, clock, alone).then((cues): Captions => ({ cues }));
    void read.then(
      (found) => {
        if (current) setCaptions((shown) => merged(found, shown));
      },
      () => {
        if (current) setCaptions({ cues: [] });
      },
    );
    return () => {
      current = false;
    };
  });
  onSettled(() =>
    source.listen((korean) => {
      if (korean.kind === "captions") setCaptions((shown) => arrived(shown, korean));
    }),
  );
  return captions;
}

/** `found` with the Korean that came while it was read, if it is the same list. */
function merged(found: Captions, shown: Captions): Captions {
  if (!found.revision || found.revision !== shown.revision) return found;
  const sentences = found.sentences?.map((sentence, index) => ({
    ...sentence,
    korean: sentence.korean ?? shown.sentences?.[index]?.korean ?? null,
  }));
  return { ...found, sentences };
}

function arrived(shown: Captions, korean: Extract<Korean, { kind: "captions" }>): Captions {
  if (shown.revision !== korean.revision || !shown.sentences) return shown;
  const sentences = [...shown.sentences];
  for (const { index, text } of korean.sentences) {
    const sentence = sentences[index];
    if (sentence) sentences[index] = { ...sentence, korean: text };
  }
  return { ...shown, sentences };
}

/** What the captions show at each second. Undefined where nothing can show. */
export function captionTrack(captions: Captions | undefined, elsewhere: boolean) {
  if (elsewhere || !captions?.cues.length) return undefined;
  const { cues, sentences = [] } = captions;
  const cuesAt = playing(cues);
  const sentencesAt = playing(sentences);
  const sentenceOf = new Map(
    sentences.flatMap((sentence) =>
      cues.slice(sentence.from, sentence.to).map((cue) => [cue, sentence] as const),
    ),
  );
  return (seconds: number, mode: Exclude<CaptionMode, "off">): CaptionLines => {
    let shown = cuesAt(seconds);
    const joined = mode === "original" ? [] : sentencesAt(seconds);
    if (mode === "korean") shown = shown.filter((cue) => !sentenceOf.get(cue)?.korean);
    return {
      original: shown.map((cue) => cue.text).join("\n"),
      korean: joined.flatMap((sentence) => sentence.korean ?? []).join("\n"),
      room: mode === "both" && joined.length > 0,
    };
  };
}

/**
 * Finds the rows that hold a second. Rows arrive by start. Index cumulative ends so a seek can
 * find even a long row underneath several shorter ones without walking from the beginning.
 */
function playing<T extends { start: number | null; end: number | null }>(rows: T[]) {
  let latest = 0;
  const ends = rows.map((row) => (latest = Math.max(latest, row.end ?? 0)));
  return (seconds: number) => {
    let low = 0;
    let high = ends.length;
    while (low < high) {
      const mid = Math.floor((low + high) / 2);
      if (ends[mid] <= seconds) low = mid + 1;
      else high = mid;
    }
    const found: T[] = [];
    for (let i = low; i < rows.length; i++) {
      const row = rows[i];
      if (row.start == null || row.start > seconds) break;
      if (row.end != null && seconds < row.end) found.push(row);
    }
    return found;
  };
}
