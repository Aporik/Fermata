import { createSignal } from "solid-js";
import type {
  EntryStatus,
  ImportChannel,
  ImportStatus,
  PlanEntry,
  PlanGroup,
} from "../desktop/bindings";
import { channelName, terminal, type Statuses } from "./plan";

/** How many entries a full block has. */
const BLOCK = 50;

interface Job {
  entry: PlanEntry;
  /** The name of the channel that receives it. */
  channel: string;
  status: ImportStatus;
}

interface Progress {
  /** Nothing before the first entry starts, and between one entry and the next. */
  active?: Job;
  ended: number;
  /**
   * The entries that ended, the last one first, in blocks that are all full but the first one. Only
   * the first one changes, so that a long list lays out no other block for the next entry.
   */
  blocks: Job[][];
  failed: number;
  cancelled: number;
}

export type Batch = ReturnType<typeof followBatch>;

/**
 * Follows the statuses of a batch of `groups`, whose entries run one at a time. `progress` changes
 * once per frame at most, however many statuses arrive. `onDone` does not wait for a frame, since a
 * hidden window has none.
 */
export function followBatch(groups: PlanGroup[], channels: ImportChannel[], onDone: () => void) {
  const left = new Map(
    groups.flatMap(({ target, entries }) => {
      const channel = channelName(target, channels);
      return entries.map((entry) => [entry.id, { entry, channel }] as const);
    }),
  );
  const total = left.size;
  const statuses: Statuses = {};
  const blocks: Job[][] = [];
  let active: Job | undefined;
  let failed = 0;
  let cancelled = 0;
  let frame: number | undefined;
  const [progress, setProgress] = createSignal<Progress>({
    ended: 0,
    blocks: [],
    failed,
    cancelled,
  });
  return {
    total,
    /** How each entry that ended did. */
    statuses,
    get progress() {
      return progress();
    },
    get done() {
      return left.size === 0;
    },
    report: ({ entry, status }: EntryStatus) => {
      const job = left.get(entry);
      if (!job) return;
      if (terminal(status)) {
        left.delete(entry);
        statuses[entry] = status;
        if (!blocks.length || blocks[0].length === BLOCK) blocks.unshift([]);
        blocks[0] = [{ ...job, status }, ...blocks[0]];
        active = undefined;
        if (status.state === "failed") failed++;
        if (status.state === "cancelled") cancelled++;
      } else active = { ...job, status };
      if (left.size) {
        frame ??= requestAnimationFrame(() => {
          frame = undefined;
          setProgress({
            active,
            ended: total - left.size,
            blocks: [...blocks],
            failed,
            cancelled,
          });
        });
      } else {
        if (frame !== undefined) cancelAnimationFrame(frame);
        onDone();
      }
    },
  };
}
