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

export interface ReviewGroup {
  target: Target;
  included: PlanEntry[];
  /** A rename or merge also moves skipped and excluded entries. */
  movableIds: EntryId[];
}

export function review(plan: ImportPlan) {
  const assigned: ReviewGroup[] = [];
  const skipped: PlanEntry[] = [];
  const excluded: PlanEntry[] = [];
  const unassigned: PlanEntry[] = [];
  let ready = 0;
  let attach = 0;
  for (const group of plan.groups) {
    const entries: PlanEntry[] = [];
    for (const entry of group.entries) {
      if (entry.excluded) excluded.push(entry);
      else if (!includesEntry(entry)) skipped.push(entry);
      else if (group.target.kind === "unassigned") unassigned.push(entry);
      else {
        entries.push(entry);
        if (entry.verdict.kind === "attach") attach++;
        else ready++;
      }
    }
    if (entries.length)
      assigned.push({
        target: group.target,
        included: entries,
        movableIds: group.entries.filter((e) => e.verdict.kind !== "attach").map((e) => e.id),
      });
  }
  return { assigned, unassigned, skipped, excluded, ready, attach, total: ready + attach };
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
