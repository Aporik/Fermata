import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, useContext } from "solid-js";
import type { ItemId, SummaryJob, SummaryView } from "../../desktop/bindings";
import { apiProblems } from "../../downloads/api-problems";
import { Transcripts as Jobs } from "../../downloads/transcripts";
import type { Transcript } from "../transcripts/transcripts";

const ENDED = new Set<SummaryJob["stage"]["state"]>(["done", "failed", "cancelled"]);

/** The item's talk segments and saved summary, and its summary runs. */
export interface Talk {
  view: () => SummaryView | undefined;
  /** A run of this item that has not ended. */
  active: () => SummaryJob | undefined;
  starting: () => boolean;
  /** `요약 생성`, or `요약 다시 생성` once a result is saved. */
  generate: () => Promise<void>;
  reload: () => Promise<void>;
  /** The Downloads source that runs summaries is there. */
  runnable: () => boolean;
}

/** Reads again after a transcript or setlist edit, a rerun, and when a run of the item ends. */
export function createTalk(options: {
  item: () => ItemId;
  /** The page plays the saved item, whose clock summaries count. */
  saved: () => boolean;
  transcript: Transcript;
  /** The setlist, whose songs bound the talk windows before a summary. */
  songs: () => unknown;
  read: (item: ItemId) => Promise<SummaryView>;
}): Talk {
  const jobs = useContext(Jobs);
  const [view, setView] = createSignal<SummaryView>();
  const [job, setJob] = createSignal<SummaryJob>();
  const [starting, setStarting] = createSignal(false);
  let request = 0;
  let polled = 0;
  /** Until the request returns, the listed job is still the previous run's. */
  let launching = false;
  /** The next look reads the run this page just started, which may have failed already. */
  let launched = false;

  async function reload() {
    const asked = ++request;
    try {
      const found = await options.read(options.item());
      if (asked === request) setView(found);
    } catch {
      // Keep the last readable result while the Archive is away.
    }
  }

  createEffect(
    () => ({
      item: options.item(),
      saved: options.saved(),
      transcript: options.transcript.view(),
      songs: options.songs(),
    }),
    ({ saved, transcript }) => {
      request += 1;
      if (!saved) {
        setView(undefined);
        return;
      }
      if (transcript !== undefined) void reload();
    },
  );

  const active = () => {
    const found = job();
    return found && !ENDED.has(found.stage.state) ? found : undefined;
  };

  async function poll(item: ItemId) {
    if (!jobs || launching) return;
    const asked = ++polled;
    const fresh = launched;
    launched = false;
    try {
      const found = (await jobs.summaryJobs()).find((row) => row.item === item);
      if (asked !== polled || item !== options.item()) return;
      const stage = found?.stage;
      const state = stage?.state;
      if (stage?.state === "failed" && (active() || fresh))
        toast.error("요약을 만들지 못했어요.", {
          description: stage.problem ? apiProblems[stage.problem] : undefined,
        });
      if (state === "done" && job()?.stage.state !== "done") void reload();
      setJob(found);
    } catch {
      // The next look tries again.
    }
  }

  createEffect(
    () => (options.saved() ? options.item() : undefined),
    (item) => {
      setJob(undefined);
      if (!item || !jobs) return;
      void poll(item);
      const timer = setInterval(() => void poll(item), 1000);
      return () => {
        polled += 1;
        clearInterval(timer);
      };
    },
  );

  async function generate() {
    if (!jobs || starting() || active()) return;
    const item = options.item();
    setStarting(true);
    launching = true;
    polled += 1;
    try {
      await jobs.summarize(item, view()?.overview != null);
      launching = false;
      launched = true;
      setJob(undefined);
      await poll(item);
    } catch {
      toast.error("요약 생성을 시작하지 못했어요.");
      await reload();
    } finally {
      launching = false;
      setStarting(false);
    }
  }

  return {
    view,
    active,
    starting,
    generate,
    reload,
    runnable: createMemo(() => jobs !== undefined),
  };
}
