import { createEffect, createMemo, createSignal } from "solid-js";
import type {
  ItemId,
  LibraryItem,
  SingingJobs,
  SummaryJob,
  TranscriptJob,
} from "../desktop/bindings";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import type { OrganizeSource } from "../organize/source";
import { toastError } from "../ui/components/error-text";
import type { Downloads } from "./downloads";
import { isOver } from "./ended";
import { createPace, describeLeft } from "./pace";
import type { DownloadsSource } from "./source";
import { saveStates } from "./step";
import { groupWork, stepKey } from "./work";
import { kinds, type Again, type Kind, type WorkStep } from "./work-step";

export type Work = ReturnType<typeof createWork>;

/** Analyses do not report their changes, so their jobs are read again this often. */
const SHOWN_EVERY_MS = 1000;
const HIDDEN_EVERY_MS = 5000;

/** What the last reads of the analyses said. */
interface Analyses {
  singing: SingingJobs;
  transcripts: TranscriptJob[];
  summaries: SummaryJob[];
  /** When each ended one did, or `undefined` when it had before the first read. */
  endedAt: ReadonlyMap<string, number | undefined>;
  /** Kinds whose last read failed. They keep what the read before it said. */
  lost: Kind[];
}

/** A step of one video. */
export interface Target {
  item: ItemId;
  step: WorkStep;
}

const targetKey = ({ item, step }: Target) => stepKey(item, step);

/**
 * All the work on videos for Downloads and the sidebar. Joins the saves and recordings that the
 * app follows with the analyses, which it reads again and again.
 */
export function createWork(options: {
  downloads: Downloads;
  live: Live;
  source: () => DownloadsSource;
  organize: () => Pick<OrganizeSource, "items">;
  /** Whether Downloads shows, so its numbers have to move. */
  shown: () => boolean;
  /** Counts the changes to the library, which can change where a video plays. */
  changes: () => number;
}) {
  const { downloads, live } = options;
  const [analyses, setAnalyses] = createSignal<Analyses>();
  const [videos, setVideos] = createSignal<ReadonlyMap<ItemId, LibraryItem>>();
  const [unnamed, setUnnamed] = createSignal(false);
  const [now, setNow] = createSignal(Date.now());
  const [left, setLeft] = createSignal<ReadonlyMap<string, string>>(new Map());
  /** Failures cleared from the list. Cards and menus still go by them, and the next state is new. */
  const [cleared, setCleared] = createSignal<ReadonlySet<object>>(new Set<object>());
  const uncleared = <T extends object>(state: T | undefined) =>
    state && !cleared().has(state) ? state : undefined;

  let reads = 0;
  async function readAnalyses() {
    const turn = ++reads;
    const source = options.source();
    const [singing, transcripts, summaries] = await Promise.allSettled([
      source.singingJobs(),
      source.transcriptJobs(),
      source.summaryJobs(),
    ]);
    // A slower earlier read never replaces a newer one.
    if (turn !== reads) return;
    const at = Date.now();
    setNow(at);
    setAnalyses((before) => {
      const jobs = {
        singing: settled(singing, before?.singing ?? { jobs: [], prefetch: null }),
        transcripts: settled(transcripts, before?.transcripts ?? []),
        summaries: settled(summaries, before?.summaries ?? []),
      };
      const endedAt = new Map<string, number | undefined>();
      const note = (kind: Kind, own: { item: ItemId; stage: { state: string } }[]) => {
        for (const { item, stage } of own) {
          if (!["done", "failed", "cancelled"].includes(stage.state)) continue;
          const key = stepKey(item, { kind });
          const seen = !before || before.endedAt.has(key);
          endedAt.set(key, seen ? before?.endedAt.get(key) : at);
        }
      };
      note("singing", jobs.singing.jobs);
      note("transcript", jobs.transcripts);
      note("summary", jobs.summaries);
      const lost: Kind[] = [];
      if (singing.status === "rejected") lost.push("singing");
      if (transcripts.status === "rejected") lost.push("transcript");
      if (summaries.status === "rejected") lost.push("summary");
      return { ...jobs, endedAt, lost };
    });
  }

  const items = createMemo(() => {
    const read = analyses();
    const ids = new Set<ItemId>([
      ...live.items(),
      ...downloads.items(),
      ...downloads.chatItems(),
      ...downloads.ended().map(({ item }) => item),
      ...(read?.singing.jobs ?? []).map(({ item }) => item),
      ...(read?.transcripts ?? []).map(({ item }) => item),
      ...(read?.summaries ?? []).map(({ item }) => item),
    ]);
    return [...ids].sort().join(" ");
  });
  /** Whether every kind of work was read once, or could not be. */
  const listed = createMemo(
    () =>
      analyses() !== undefined && downloads.listed() !== "reading" && live.listed() !== "reading",
  );
  /**
   * When Fermata looks at each scheduled stream next. A look can move the start that the video
   * holds, and it changes when the next one is due. Keeps a time through the look itself.
   */
  const looks = createMemo<ReadonlyMap<ItemId, string>>(
    () =>
      new Map(
        live.open().flatMap((item) => {
          const state = live.recording(item);
          return state?.state === "waiting" && state.next ? [[item, state.next]] : [];
        }),
      ),
    { equals: (before, now) => [...now].every(([item, next]) => before.get(item) === next) },
  );
  let known: ReadonlyMap<ItemId, LibraryItem> | undefined;
  let reading = false;
  /** What the work needed last while a read was under way. */
  let waiting: { ids: ItemId[]; changed: boolean } | undefined;
  /**
   * Reads the videos with `ids`, one read at a time. Requests during a read share one more read
   * after it, unless it brought all they need. `changed` ones need an answer that is newer.
   */
  async function readVideos(ids: ItemId[], changed: boolean) {
    if (reading) {
      waiting = { ids, changed: changed || waiting?.changed === true };
      return;
    }
    reading = true;
    let found: LibraryItem[] | undefined;
    try {
      found = ids.length ? await options.organize().items(ids) : [];
    } catch {
      // Said below, unless another read follows.
    }
    reading = false;
    const asked = new Set(ids);
    const next = waiting;
    waiting = undefined;
    const more = next && (next.changed || next.ids.some((id) => !asked.has(id)));
    if (found) {
      // Rows whose videos this read left out keep them until the next one lands.
      known = new Map([
        ...(more ? (known ?? []) : []),
        ...found.map((video) => [video.id, video] as const),
      ]);
      setVideos(known);
      setUnnamed(false);
    } else if (!more) setUnnamed(true);
    if (more) void readVideos(next.ids, next.changed);
  }
  createEffect(
    () => ({
      ids: listed() ? items() : undefined,
      // Where a video plays and when it starts only matter while its row shows.
      changes: options.shown() ? options.changes() : undefined,
      looks: options.shown() ? looks() : undefined,
    }),
    ({ ids: joined, changes, looks }, before) => {
      if (joined === undefined) return;
      const ids = split(joined);
      const changed =
        changes !== undefined && (changes !== before?.changes || looks !== before.looks);
      // Work that ends leaves only known videos, so it asks for none. A read under way may drop
      // videos that show again.
      if (changed || reading || !known || ids.some((id) => !known?.has(id)))
        void readVideos(ids, changed);
    },
  );

  /** Reads everything again whose last read failed, and the analyses anyway. */
  async function read() {
    await readAnalyses();
    await Promise.all([
      downloads.listed() === "failed" && downloads.list(),
      live.listed() === "failed" && live.list(),
      unnamed() && readVideos(split(items()), false),
    ]);
  }
  createEffect(
    () => (options.shown() ? SHOWN_EVERY_MS : HIDDEN_EVERY_MS),
    (every) => {
      let timer: number | undefined;
      let stopped = false;
      async function turn() {
        // The tray keeps the window without showing it.
        if (!document.hidden) await read();
        if (!stopped) timer = window.setTimeout(() => void turn(), every);
      }
      void turn();
      return () => {
        stopped = true;
        window.clearTimeout(timer);
      };
    },
  );

  const entries = createMemo(() => {
    const read = analyses();
    const saves = new Set([...live.items(), ...downloads.items()]);
    const chats = downloads.chatItems();
    return groupWork({
      videos: videos() ?? new Map(),
      saves: new Map(
        [...saves].map((item) => {
          const { recording, promotion, save } = saveStates(downloads, live, item);
          return [
            item,
            {
              recording: uncleared(recording),
              promotion: uncleared(promotion),
              save: uncleared(save),
            },
          ];
        }),
      ),
      chats: new Map(
        chats.flatMap((item) => {
          const status = uncleared(downloads.chat(item));
          return status && !isOver(status) ? [[item, status]] : [];
        }),
      ),
      ended: downloads.ended(),
      singing: read?.singing.jobs ?? [],
      transcripts: read?.transcripts ?? [],
      summaries: read?.summaries ?? [],
      endedAt: read?.endedAt ?? new Map(),
    });
  });

  const pace = createPace();
  createEffect(
    () => ({ entries: entries(), now: now() }),
    ({ entries }) => {
      const at = Date.now();
      const lefts = new Map<string, string>();
      const running = new Set<string>();
      for (const { video, steps } of entries)
        for (const step of steps) {
          if (step.phase !== "running" || step.state !== "working" || !step.meter.pace) continue;
          const key = stepKey(video.id, step);
          const { part, done, total } = step.meter.pace;
          running.add(key);
          pace.note(key, part, done, at);
          const rest = pace.left(key, total, at);
          if (rest !== undefined) lefts.set(key, describeLeft(rest));
        }
      pace.keep(running);
      setLeft(lefts);
    },
  );

  /** Waits for every request, tells once when any failed, and shows what they changed. */
  async function settle(problem: string, requests: Promise<void>[]) {
    const answers = await Promise.allSettled(requests);
    const failed = answers.find((answer) => answer.status === "rejected");
    if (failed) toastError(problem, failed.reason);
    await readAnalyses();
  }

  async function stop({ item, step }: Target): Promise<void> {
    const source = options.source();
    switch (step.kind) {
      case "save":
        return downloads.cancel(item);
      case "chat":
        return downloads.cancelChat(item);
      case "singing":
        return source.cancelSinging(item);
      case "transcript":
        return source.cancelTranscript(item);
      case "summary":
        return source.cancelSummary(item);
      default: {
        const _exhaustive: never = step.kind;
        return _exhaustive;
      }
    }
  }

  async function again(item: ItemId, request: Again): Promise<void> {
    const source = options.source();
    switch (request.kind) {
      case "save":
        return downloads.save(item, request.quality);
      case "chat":
        return downloads.saveChat(item);
      case "singing":
        return source.analyzeSinging(item, request.version);
      case "transcript":
        return source.transcribe(item);
      case "summary":
        return source.summarize(item, request.regenerate);
      default: {
        const _exhaustive: never = request;
        return _exhaustive;
      }
    }
  }

  /** Clears ended steps from the list. What they brought stays. */
  function dismiss(targets: readonly Target[]) {
    const source = options.source();
    const of = (kind: Kind) =>
      targets.flatMap(({ item, step }) => (step.kind === kind ? item : []));
    const failures = new Set<object>(cleared());
    for (const item of of("save")) {
      downloads.forgetEnd({ item, chat: false });
      const { recording, promotion, save } = saveStates(downloads, live, item);
      if (recording && !isOpen(recording)) failures.add(recording);
      if (promotion?.state === "replayFailed") failures.add(promotion);
      if (save?.state === "failed") failures.add(save);
    }
    for (const item of of("chat")) {
      downloads.forgetEnd({ item, chat: true });
      const status = downloads.chat(item);
      if (status?.state === "failed") failures.add(status);
    }
    setCleared(failures);
    const requests: Promise<void>[] = [];
    const [singing, transcripts, summaries] = [of("singing"), of("transcript"), of("summary")];
    if (singing.length) requests.push(source.dismissSinging(singing));
    if (transcripts.length) requests.push(source.dismissTranscripts(transcripts));
    if (summaries.length) requests.push(source.dismissSummaries(summaries));
    if (requests.length) void settle("목록에서 지우지 못했어요.", requests);
  }

  return {
    entries,
    /** The progress of the singing model that no analysis waits for. `null` without a transfer. */
    prefetch: () => analyses()?.singing.prefetch ?? null,
    /** Whether the list can show, with the videos that it names. */
    ready: () => listed() && (videos() !== undefined || unnamed()),
    /** What could not be read, by name. Fermata keeps trying. */
    lost: () => {
      const lost = (analyses()?.lost ?? []).map((kind) => kinds[kind].label);
      if (downloads.listed() === "failed" || live.listed() === "failed" || unnamed())
        lost.unshift(kinds.save.label);
      return lost;
    },
    read,
    now,
    /** Such as `약 6분 남음`. */
    left: (target: Target) => left().get(targetKey(target)),
    stop: (targets: readonly Target[]) =>
      void settle("작업을 취소하지 못했어요.", targets.map(stop)),
    /** Asks again for steps that failed or were cancelled. */
    again: (targets: readonly Target[]) =>
      void settle(
        "작업을 시작하지 못했어요.",
        targets.flatMap(({ item, step }) =>
          "again" in step && step.again ? again(item, step.again) : [],
        ),
      ),
    dismiss,
  };
}

const settled = <T>(result: PromiseSettledResult<T>, last: T) =>
  result.status === "fulfilled" ? result.value : last;

/** The IDs in a joined list. An empty list names none, where a plain split gives one empty ID. */
const split = (joined: string): ItemId[] => (joined ? joined.split(" ") : []);
