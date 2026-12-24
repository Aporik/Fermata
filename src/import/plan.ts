import { byPublication, fileName, publicationTime } from "./format";
import type { ImportStatus, ImportFailure } from "../desktop/bindings";
import type {
  EntryId,
  Found,
  ImportChannel,
  ImportPlan,
  PlanEntry,
  PlanGroup,
  Target,
} from "../desktop/bindings";

export interface PlanActions {
  busy: boolean;
  targets: Target[];
  channels: ImportChannel[];
  move(ids: EntryId[], target: Target): boolean;
  exclude(ids: EntryId[], excluded: boolean): boolean;
}

/** The channel that a target adds to, where it exists. */
export function channelOf(target: Target) {
  return target.kind === "existing" ? target.channel : undefined;
}

export function targetKey(target: Target) {
  switch (target.kind) {
    case "existing":
      return "existing:" + target.channel;
    case "new":
      return "new:" + (target.source?.id ?? "") + ":" + target.name;
    case "unassigned":
      return "unassigned";
  }
}

export function channelName(target: Target, channels: ImportChannel[]) {
  switch (target.kind) {
    case "existing":
      return channels.find((channel) => channel.id === target.channel)?.name ?? "알 수 없는 채널";
    case "new":
      return target.name;
    case "unassigned":
      return "채널 미지정";
  }
}

export function includesEntry(entry: PlanEntry) {
  return !entry.excluded && (entry.verdict.kind === "ready" || entry.verdict.kind === "attach");
}

export function batchGroups(plan: ImportPlan) {
  const assigned: PlanGroup[] = [];
  for (const group of plan.groups) {
    const entries = group.entries.filter(includesEntry);
    if (!entries.length) continue;
    if (group.target.kind === "unassigned") return;
    assigned.push({ target: group.target, entries });
  }
  return assigned.length ? assigned : undefined;
}

/** Coalesce fast scans into a single partial plan per frame. The IPC result is authoritative. */
export function scanPreview(update: (plan: ImportPlan) => void) {
  const groups = new Map<string, PlanGroup>();
  const orphans: ImportPlan["orphans"] = [];
  let frame: number | undefined;
  let closed = false;
  return {
    found(found: Found) {
      if (closed) return;
      if (found.kind === "orphan") orphans.push(found.sidecar);
      else {
        const key = targetKey(found.target);
        const group = groups.get(key) ?? { target: found.target, entries: [] };
        group.entries.push(found.entry);
        groups.set(key, group);
      }
      frame ??= requestAnimationFrame(() => {
        frame = undefined;
        update({
          groups: Array.from(groups.values(), (group) => ({
            ...group,
            entries: [...group.entries],
          })),
          orphans: [...orphans],
        });
      });
    },
    close() {
      closed = true;
      if (frame !== undefined) cancelAnimationFrame(frame);
    },
  };
}

/** Mirrors `ImportPlan::move_entries` in fermata-core. */
export function moveEntries(plan: ImportPlan, ids: EntryId[], target: Target): ImportPlan {
  const selected = new Set(ids);
  const moved: PlanEntry[] = [];
  const groups = plan.groups.map((group) => ({
    target: group.target,
    entries: group.entries.filter((entry) => {
      const moves = selected.has(entry.id) && entry.verdict.kind !== "attach";
      if (moves) moved.push(entry);
      return !moves;
    }),
  }));
  const destination = groups.find((group) => targetKey(group.target) === targetKey(target));
  if (destination) {
    for (const entry of moved) destination.entries.push(entry);
  } else if (moved.length) {
    const unassigned = groups.findIndex((group) => group.target.kind === "unassigned");
    groups.splice(unassigned < 0 ? groups.length : unassigned, 0, { target, entries: moved });
  }
  return { ...plan, groups: groups.filter((group) => group.entries.length > 0) };
}

export function setExcluded(plan: ImportPlan, ids: EntryId[], excluded: boolean): ImportPlan {
  const selected = new Set(ids);
  return {
    ...plan,
    groups: plan.groups.map((group) => ({
      ...group,
      entries: group.entries.map((entry) =>
        selected.has(entry.id) ? { ...entry, excluded } : entry,
      ),
    })),
  };
}

export const failures: Record<ImportFailure, string> = {
  unassignedEntries: "채널을 지정하지 않은 영상이 있어요.",
  missingTool: "앱에 포함된 도구가 없어요.",
  unreadable: "파일을 읽을 수 없어요.",
  unsupported: "오디오나 영상이 없는 파일이에요.",
  alreadyImporting: "이 파일을 이미 가져오고 있어요.",
  insideArchive: "아카이브 안에 있는 파일이에요.",
  invalidYoutubeId: "YouTube 영상 ID가 올바르지 않아요.",
  duplicate: "이 YouTube 영상이 이미 있어요.",
  alreadyImported: "이미 가져온 파일이에요.",
  copy: "파일을 복사하지 못했어요.",
  archive: "아카이브에 저장하지 못했어요.",
};

export function terminal(status: ImportStatus | undefined) {
  return status?.state === "done" || status?.state === "failed" || status?.state === "cancelled";
}

export type Statuses = Partial<Record<EntryId, ImportStatus>>;
export type Category =
  | "unassigned"
  | "ready"
  | "attach"
  | "skipped"
  | "excluded"
  | "failed"
  | "cancelled";
export interface Row {
  key: string;
  title: string;
  path: string;
  category: Category;
  channel: string;
  target?: Target;
  entry?: PlanEntry;
  status?: ImportStatus;
}
function category(entry: PlanEntry, target: Target, status?: ImportStatus): Category {
  if (entry.excluded) return "excluded";
  if (status?.state === "failed" || status?.state === "cancelled") return status.state;
  if (!includesEntry(entry)) return "skipped";
  if (target.kind === "unassigned") return "unassigned";
  return entry.verdict.kind === "attach" ? "attach" : "ready";
}
const priority: Record<Category, number> = {
  failed: 0,
  cancelled: 1,
  unassigned: 2,
  attach: 3,
  ready: 4,
  skipped: 5,
  excluded: 6,
};

/** Rows of `previous` that say the same are kept, so that a list redraws only the others. */
export function rowsOf(
  plan: ImportPlan,
  channels: ImportChannel[],
  statuses?: Statuses,
  previous: Row[] = [],
) {
  const kept = new Map(previous.map((row) => [row.key, row]));
  const listed: { row: Row; entry: PlanEntry; time: number }[] = [];
  for (const { target, entries } of plan.groups) {
    const channel = channelName(target, channels);
    for (const entry of entries) {
      const status = statuses?.[entry.id];
      const row: Row = {
        key: String(entry.id),
        entry,
        target,
        channel,
        status,
        path: entry.media,
        title: entry.title,
        category: category(entry, target, status),
      };
      const old = kept.get(row.key);
      listed.push({
        row: old && sameRow(old, row) ? old : row,
        entry,
        time: publicationTime(entry.published),
      });
    }
  }
  listed.sort((a, b) => priority[a.row.category] - priority[b.row.category] || byPublication(a, b));
  const rows = listed.map(({ row }) => row);
  for (const orphan of plan.orphans)
    rows.push(
      kept.get(orphan.path) ?? {
        key: orphan.path,
        path: orphan.path,
        title: fileName(orphan.path),
        channel: "",
        category: "skipped",
      },
    );
  return rows;
}

/** The title and the path come from the entry. */
function sameRow(a: Row, b: Row) {
  return (
    a.entry === b.entry &&
    a.target === b.target &&
    a.channel === b.channel &&
    a.status === b.status &&
    a.category === b.category
  );
}

export function tally(rows: Row[]) {
  const counts: Record<Category, number> = {
    ready: 0,
    attach: 0,
    unassigned: 0,
    skipped: 0,
    excluded: 0,
    cancelled: 0,
    failed: 0,
  };
  for (const row of rows) counts[row.category]++;
  return counts;
}
