import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, useContext } from "solid-js";
import { Transcripts as Jobs } from "../../downloads/transcripts";
import type { ItemId, TranscriptJob, VersionId } from "../../desktop/bindings";
import { createCaptions, type Captions } from "./captions";
import type { Clock } from "../setlists/source";
import { isKorean, TranslationContext } from "../translation/translation";
import {
  CHANGED,
  type Edit,
  type Option,
  type Row,
  type TranscriptSource,
  type View,
} from "./source";
import { toastError } from "../../ui/components/error-text";

/** The transcript of one item, and the edits the panel makes to it. */
export interface Transcript {
  /** Undefined until the first read finishes, null if the transcript could not be read. */
  view: () => View | null | undefined;
  /** The tab shows: an item with saved media, or captions online. */
  visible: () => boolean;
  /** The shown source is Fermata's transcript on the item's clock, which the person edits. */
  editable: () => boolean;
  editing: () => boolean;
  setEditing: (on: boolean) => void;
  /** Saves an edit, after any still on its way. `false` when it failed, which a toast says. */
  apply: (edit: Edit) => Promise<boolean>;
  /** Shows another source: saved as the person's choice, or online only for this page. */
  choose: (key: string) => void;
  captions: () => Captions;
  job: () => TranscriptJob | undefined;
  poll: () => Promise<void>;
}

export function createTranscript(options: {
  item: () => ItemId;
  source: TranscriptSource;
  clock: () => Clock;
  /** The page plays saved media, which Fermata transcribes. */
  saved: () => boolean;
  hasMedia: () => boolean;
  alone: () => VersionId | null;
  /** A source to show in place of the person's choice until they choose one, never saved. */
  pick: () => string | undefined;
}): Transcript {
  const [view, setView] = createSignal<View | null>();
  const [editing, setEditing] = createSignal(false);
  const [changes, setChanges] = createSignal(0);
  const refreshCaptions = () => setChanges((count) => count + 1);
  /** The source shown in place of the person's choice, which the page never saves. */
  let picked: string | null = null;
  // What edits are made on, which a read right after a write would not see yet.
  let latest: View | undefined;
  let queue: Promise<unknown> = Promise.resolve();
  let generation = 0;

  function show(found: View) {
    latest = found;
    setView(found);
  }

  /** A transcript that cannot be read, such as while the Archive is away, leaves the tab out. */
  async function load(item = options.item(), clock = options.clock()) {
    const asked = generation;
    try {
      const found = await options.source.view(item, clock, picked);
      if (asked === generation) show(found);
    } catch {
      if (asked === generation && !latest) setView(null);
    }
  }

  let shown: { item: ItemId; on: Clock["on"]; pick: string | undefined } | undefined;
  createEffect(
    () => ({ item: options.item(), clock: options.clock(), pick: options.pick() }),
    ({ item, clock, pick }) => {
      generation += 1;
      // A length the online player reports later keeps the rows and the source picked.
      if (shown?.item !== item || shown.on !== clock.on || shown.pick !== pick) {
        shown = { item, on: clock.on, pick };
        latest = undefined;
        setView(undefined);
        setEditing(false);
        picked = pick ?? null;
      }
      void load(item, clock);
    },
  );

  /** Runs after the edits on their way, so each names the revision the last one left. */
  function queued<T>(task: () => Promise<T>) {
    const run = queue.then(task);
    queue = run.catch(() => undefined);
    return run;
  }

  function apply(edit: Edit) {
    return queued(async () => {
      const now = latest;
      if (!now) return false;
      const asked = generation;
      // A choice the person saves shows in place of the source picked for the page.
      const choosing = edit.kind === "choose";
      try {
        const found = await options.source.edit(
          options.item(),
          now.revision,
          edit,
          options.clock(),
          choosing ? null : picked,
        );
        if (asked === generation) {
          if (choosing) picked = null;
          else refreshCaptions();
          show(found);
        }
        return true;
      } catch (error) {
        if (String(error) === CHANGED) {
          refreshCaptions();
          await load();
          toast.error("스크립트가 바뀌어 다시 불러왔어요.");
        } else toastError("스크립트를 저장하지 못했어요.", error);
        return false;
      }
    });
  }

  const jobs = useContext(Jobs);
  const [job, setJob] = createSignal<TranscriptJob>();
  const reload = () => queued(() => load());

  // Watch for a completed run even with the reader closed or a saved item playing online.
  async function poll(item: ItemId) {
    if (!jobs) return;
    try {
      const mine = (await jobs.transcriptJobs()).find((found) => found.item === item);
      if (item !== options.item()) return;
      const was = job()?.stage.state;
      setJob(mine);
      const now = mine?.stage.state;
      if (was !== "done" && now === "done") {
        refreshCaptions();
        void reload();
      }
      if (was && was !== "failed" && was !== "done" && was !== "cancelled" && now === "failed")
        toast.error("스크립트를 만들지 못했어요.");
    } catch {
      // The next look tries again.
    }
  }

  createEffect(
    () => (options.hasMedia() ? options.item() : undefined),
    (item) => {
      if (!item || !jobs) return;
      void poll(item);
      const timer = setInterval(() => void poll(item), 1000);
      return () => clearInterval(timer);
    },
  );

  const translation = useContext(TranslationContext);
  const korean = createMemo(() => isKorean(translation.captionMode()));
  const captions = createCaptions(
    () => ({
      item: options.item(),
      clock: options.clock(),
      alone: options.alone(),
      changes: changes(),
      korean: korean(),
    }),
    {
      captions: (item, clock, alone) => options.source.captions(item, clock, alone),
      translated: (item, clock, alone) => translation.source().captions(item, clock, alone),
      listen: (listener) => translation.listen(listener),
    },
  );

  const online = () => options.clock().on === "remote";

  return {
    view,
    visible: createMemo(() => {
      const found = view();
      if (!found) return false;
      return online() ? found.sources.length > 0 : options.saved() || found.sources.length > 0;
    }),
    editable: createMemo(() => !online() && view()?.shown === "generated"),
    editing,
    setEditing,
    apply,
    choose(key) {
      if (online()) {
        picked = key;
        void queued(() => load());
      } else void apply({ kind: "choose", source: key });
    },
    captions,
    job,
    poll: () => {
      setJob(undefined);
      return poll(options.item());
    },
  };
}

/** What a source is called, such as `자막 · 일본어`. */
export function sourceLabel(option: Option) {
  if (option.kind === "generated") return "음성 인식";
  const kind = option.kind === "subtitles" ? "자막" : "자동 자막";
  return option.language ? `${kind} · ${languageName(option.language)}` : kind;
}

const languages = new Intl.DisplayNames(["ko"], { type: "language" });

function languageName(code: string) {
  try {
    return languages.of(code) ?? code;
  } catch {
    return code;
  }
}

/** The row's start on the bar, where the player can seek to it. */
export const startAt = (row: Row) => row.start.at ?? undefined;

/** The row's time as the list shows it: on the bar, else as written. */
export const shownTime = (row: Row) => row.start.at ?? row.start.seconds ?? 0;

/** The row that plays at `seconds`: the last to start among those that hold it. */
export function playingRow(rows: Row[], seconds: number) {
  let found: Row | undefined;
  for (const row of rows) {
    const start = row.start.at;
    const end = row.end.at;
    if (start == null || end == null || start > seconds) continue;
    if (seconds < end) found = row;
  }
  return found;
}
