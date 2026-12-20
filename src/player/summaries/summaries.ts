import { createEffect, createMemo, createSignal } from "solid-js";
import type { SummaryView } from "../../desktop/bindings";
import type { Transcript } from "../transcripts/transcripts";

/** Recheck both the shown source and the cited source after a transcript edit or rerun. */
export function createSummary(options: {
  saved: () => boolean;
  transcript: Transcript;
  read: () => Promise<SummaryView>;
}) {
  const [view, setView] = createSignal<SummaryView>();
  let request = 0;

  async function reload() {
    const asked = ++request;
    try {
      const found = await options.read();
      if (asked === request) setView(found);
    } catch {
      // Keep the last readable result while the Archive is away.
    }
  }

  createEffect(
    () => ({ saved: options.saved(), transcript: options.transcript.view() }),
    ({ saved, transcript }) => {
      request += 1;
      if (!saved) {
        setView(undefined);
        return;
      }
      if (transcript !== undefined) void reload();
    },
  );
  return {
    view,
    visible: createMemo(() => options.saved() && (view()?.playable || !!view()?.claims.length)),
    reload,
  };
}
