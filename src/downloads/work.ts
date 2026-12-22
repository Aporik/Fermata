import type {
  DownloadStatusDto,
  ItemId,
  LibraryItem,
  SingingJob,
  SummaryJob,
  TranscriptJob,
} from "../desktop/bindings";
import { formatWhole } from "../ui/format";
import type { Ended } from "./ended";
import type { SaveStates } from "./step";
import {
  downloadStep,
  kinds,
  saveStep,
  singingStep,
  summaryStep,
  transcriptStep,
  type Kind,
  type WorkStep,
} from "./work-step";

/** The sections of Downloads. A video stands in the first one that any of its steps belongs to. */
export const sections = [
  { phase: "problem", title: "확인이 필요해요" },
  { phase: "running", title: "진행 중" },
  { phase: "waiting", title: "대기 중" },
  { phase: "done", title: "완료" },
] as const satisfies { phase: WorkStep["phase"]; title: string }[];

export type Phase = (typeof sections)[number]["phase"];

/** Everything Fermata does for one video. */
export interface Entry {
  video: LibraryItem;
  /** In the order of `kinds`, at most one of each. */
  steps: WorkStep[];
  /** The step that the video's row speaks for. Its phase is the entry's section. */
  lead: WorkStep;
}

export interface Snapshot {
  videos: ReadonlyMap<ItemId, LibraryItem>;
  saves: ReadonlyMap<ItemId, SaveStates>;
  chats: ReadonlyMap<ItemId, DownloadStatusDto>;
  ended: readonly Ended[];
  singing: readonly SingingJob[];
  transcripts: readonly TranscriptJob[];
  summaries: readonly SummaryJob[];
  /** When an analysis ended, by [`stepKey`], where that was seen. */
  endedAt: ReadonlyMap<string, number | undefined>;
}

export const stepKey = (item: ItemId, { kind }: { kind: Kind }) => `${kind}:${item}`;

const rank = (step: WorkStep) => sections.findIndex(({ phase }) => phase === step.phase);
const order = Object.keys(kinds);

/**
 * One entry for each video with work, in the order that Downloads lists them. Leaves out a video
 * that the Archive no longer holds.
 */
export function groupWork(snapshot: Snapshot): Entry[] {
  const steps = new Map<ItemId, WorkStep[]>();
  function add(item: ItemId, step: WorkStep | undefined) {
    if (!step) return;
    const own = steps.get(item) ?? [];
    // An ended save comes after the live ones, which say more.
    if (own.some(({ kind }) => kind === step.kind)) return;
    const at = snapshot.endedAt.get(stepKey(item, step));
    own.push(step.phase === "done" && at !== undefined ? { ...step, at } : step);
    steps.set(item, own);
  }
  for (const [item, states] of snapshot.saves)
    add(item, saveStep(states, snapshot.videos.get(item)?.published ?? null));
  for (const [item, status] of snapshot.chats) add(item, downloadStep("chat", status));
  for (const { item, chat, status, at } of snapshot.ended)
    add(item, downloadStep(chat ? "chat" : "save", status, at));
  for (const job of snapshot.singing) add(job.item, singingStep(job));
  for (const job of snapshot.transcripts) add(job.item, transcriptStep(job));
  for (const job of snapshot.summaries) add(job.item, summaryStep(job));

  const entries: Entry[] = [];
  for (const [item, own] of steps) {
    const video = snapshot.videos.get(item);
    if (!video) continue;
    own.sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind));
    const lead = own.reduce((first, step) => (rank(step) < rank(first) ? step : first));
    entries.push({ video, steps: own, lead });
  }
  return entries.sort(
    (a, b) =>
      rank(a.lead) - rank(b.lead) ||
      urgency(a.lead) - urgency(b.lead) ||
      (endOf(b) ?? 0) - (endOf(a) ?? 0),
  );
}

/** Where a step stands among the others of its section. Equal ones keep the order they came in. */
function urgency(step: WorkStep) {
  switch (step.phase) {
    // One sign-in lets every blocked save go on.
    case "problem":
      return step.state === "blocked" ? 0 : 1;
    case "running":
      return step.state === "recording" ? 0 : 1;
    // A replay can take days, and a save that tries again later lets the others go first.
    case "waiting":
      return step.for === "broadcast" ? 0 : step.for === "replay" ? 3 : step.reason ? 2 : 1;
    case "done":
      return 0;
    default: {
      const _exhaustive: never = step;
      return _exhaustive;
    }
  }
}

/** When the last step of a finished video ended, where that was seen. */
export function endOf({ steps }: Entry) {
  const ends = steps.flatMap((step) => (step.phase === "done" ? (step.at ?? []) : []));
  return ends.length ? Math.max(...ends) : undefined;
}

/** What a recording lacks of its broadcast. */
export const gapsOf = (step: WorkStep) =>
  step.phase === "running" && step.state === "recording" ? step.gaps : [];

/** Whether a row has more below it than it says itself. */
export const canOpen = ({ steps, lead }: Entry) => steps.length > 1 || gapsOf(lead).length > 0;

/** What a row that can open has below it, such as `작업 3개 중 1개 완료`. */
export function describeSteps({ steps, lead }: Entry) {
  if (steps.length === 1) return describeGaps(gapsOf(lead));
  const count = (test: (step: WorkStep) => boolean) => steps.filter(test).length;
  const failed = count((step) => step.phase === "problem" && step.state === "failed");
  const running = count(({ phase }) => phase === "running");
  // One that was cancelled brought nothing.
  const done = count((step) => step.phase === "done" && step.outcome !== "cancelled");
  const all = `작업 ${steps.length}개`;
  if (failed > 1) return `${all} 중 ${failed}개 실패`;
  if (lead.phase === "problem" && running) return `${all} 중 ${running}개 진행 중`;
  return done && done < steps.length ? `${all} 중 ${done}개 완료` : all;
}

export const describeGaps = (gaps: readonly string[]) => `빠진 구간 ${formatWhole(gaps.length)}곳`;

/**
 * What stands beside the channel of a video with one step: how far it is, or what it is where its
 * status does not say. Saving the video goes without saying.
 */
export function describeStep({ lead }: Entry) {
  if (lead.phase === "running" && lead.state === "working" && lead.meter.amount)
    return lead.meter.amount;
  const { label, short } = kinds[lead.kind];
  return lead.kind === "save" || lead.label.includes(short) ? undefined : label;
}

export const inSection = (entries: readonly Entry[], phase: Phase) =>
  entries.filter(({ lead }) => lead.phase === phase);

/** Whether a sign-in is all that a video needs, so its row can join the others that do. */
export const waitsForSignIn = ({ steps, lead }: Entry) =>
  steps.length === 1 && lead.phase === "problem" && lead.state === "blocked";

/** Whether a step waits for its turn, which emptying the queue takes away. */
export const isQueued = (step: WorkStep) => step.phase === "waiting" && step.for === "queue";

/** What the sidebar shows beside `다운로드`. Problems take the place of the count. */
export function badgeOf(entries: readonly Entry[]) {
  const alerts = inSection(entries, "problem").length;
  const works = (step: WorkStep) => step.phase === "running" || isQueued(step);
  const active = entries.filter(({ steps }) => steps.some(works)).length;
  return { alerts, count: alerts ? undefined : active };
}

/** Changes that a screen reader hears by name before it hears their number instead. */
const NAMED = 3;

/** What happened between two looks at the work, for a screen reader. */
export function describeChanges(before: readonly Entry[], after: readonly Entry[]): string {
  const was = new Map(
    before.flatMap(({ video, steps }) => steps.map((step) => [stepKey(video.id, step), step])),
  );
  const news: { word: string; text: string }[] = [];
  function tell({ video }: Entry, step: WorkStep, word: string | undefined) {
    if (word) news.push({ word, text: `${video.title}, ${kinds[step.kind].label} ${word}` });
  }
  const left = new Set(was.keys());
  for (const entry of after)
    for (const step of entry.steps) {
      const key = stepKey(entry.video.id, step);
      left.delete(key);
      tell(entry, step, newsOf(was.get(key), step));
    }
  // The list keeps only the last cancelled ones, so the others of a long queue just leave it.
  for (const entry of before)
    for (const step of entry.steps)
      if (isQueued(step) && left.has(stepKey(entry.video.id, step))) tell(entry, step, "취소");
  if (news.length <= NAMED) return news.map(({ text }) => text).join(". ");
  const counts = new Map<string, number>();
  for (const { word } of news) counts.set(word, (counts.get(word) ?? 0) + 1);
  return [...counts].map(([word, count]) => `${word} ${formatWhole(count)}개`).join(", ");
}

function newsOf(before: WorkStep | undefined, now: WorkStep) {
  if (before?.phase === now.phase) return undefined;
  switch (now.phase) {
    case "problem":
      return now.state === "blocked" ? now.label : "실패";
    case "running":
      return "시작";
    // All work starts by waiting, and some waits between tries, so only a retry is news.
    case "waiting":
      return before && before.phase !== "running" ? "대기 중" : undefined;
    case "done":
      return { saved: "완료", cancelled: "취소", absent: undefined }[now.outcome];
    default: {
      const _exhaustive: never = now;
      return _exhaustive;
    }
  }
}
