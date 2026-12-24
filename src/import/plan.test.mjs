import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";

// The app's modules name their imports without extensions, as the bundler resolves them.
registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (error) {
      if (!specifier.startsWith(".")) throw error;
      return next(`${specifier}.ts`, context);
    }
  },
});

const { moveEntries, rowsOf, setExcluded } = await import("./plan.ts");

const channel = { kind: "existing", channel: "channel-1" };
const unassigned = { kind: "unassigned" };
const channels = [{ id: "channel-1", name: "Channel" }];
const day = (on) => ({ precision: "day", on });
const exact = (at) => ({ precision: "exact", at });
const ago = (count, unit) => ({
  precision: "approximate",
  observed: "2025-06-10T12:00:00Z",
  ago: count,
  unit,
});

const entry = (id, title, published = null, verdict = { kind: "ready" }) => ({
  id,
  media: `C:\\Videos\\${title}.mp4`,
  sidecars: [],
  title,
  youtubeId: null,
  published,
  size: 1,
  excluded: false,
  verdict,
});
const planOf = (entries, target = channel) => ({ groups: [{ target, entries }], orphans: [] });
const ids = (rows) => rows.map((row) => row.entry?.id ?? row.key);

test("rows stand in the order of what they need", () => {
  const attach = { kind: "attach", item: "item-1" };
  const plan = {
    groups: [
      {
        target: channel,
        entries: [
          { ...entry(1, "excluded", day("2025-01-07")), excluded: true },
          entry(2, "skipped", day("2025-01-06"), { kind: "duplicate", item: "item-2" }),
          entry(3, "ready", day("2025-01-05")),
          entry(4, "attach", day("2025-01-04"), attach),
          entry(6, "cancelled", day("2025-01-02")),
          entry(7, "failed", day("2025-01-01")),
        ],
      },
      { target: unassigned, entries: [entry(5, "unassigned", day("2025-01-03"))] },
    ],
    orphans: [{ path: "C:\\Videos\\alone.info.json", kind: "info" }],
  };
  const statuses = {
    6: { state: "cancelled" },
    7: { state: "failed", reason: "copy", detail: "" },
  };
  const rows = rowsOf(plan, channels, statuses);
  assert.deepEqual(ids(rows), [7, 6, 5, 4, 3, 2, 1, "C:\\Videos\\alone.info.json"]);
  assert.equal(rows.at(-1).title, "alone.info.json");
});

test("the newest comes first, and what has no date comes last", () => {
  const plan = planOf([
    entry(1, "no date"),
    entry(2, "unknown age", ago(1, "unknown")),
    entry(3, "day", day("2025-06-09")),
    // Half a unit older than it says, so 2025-06-09T00:00Z.
    entry(4, "about a day ago", ago(1, "day")),
    entry(5, "same moment", exact("2025-06-09T00:00:00Z")),
    entry(6, "newest", exact("2025-06-09T00:00:01Z")),
    entry(7, "two weeks ago", ago(2, "week")),
  ]);
  // Known times precede the date-only entry of the same midnight.
  assert.deepEqual(ids(rowsOf(plan, channels)), [6, 4, 5, 3, 7, 1, 2]);
});

test("equal dates go by title with numbers in order, then by ID", () => {
  const titles = ["가 10회", "가 9회", "나", "B", "a", "가 9회", "[1]", "가 09회", "", "é", "e"];
  for (const published of [null, day("2025-06-09")]) {
    const entries = titles.map((title, at) => entry(titles.length - at, title, published));
    const expected = entries.toSorted(
      (a, b) => a.title.localeCompare(b.title, "ko", { numeric: true }) || a.id - b.id,
    );
    assert.deepEqual(
      ids(rowsOf(planOf(entries), channels)),
      ids(expected.map((entry) => ({ entry }))),
    );
  }
});

test("only the rows that changed are new", () => {
  const plan = {
    ...planOf([entry(1, "a"), entry(2, "b"), entry(3, "c")]),
    orphans: [{ path: "alone.srt", kind: "info" }],
  };
  const statuses = {};
  const rows = rowsOf(plan, channels, statuses);
  /** The rows that `rowsOf` makes anew, which must be what it makes without the earlier rows. */
  function renewed(next, names = channels, states = statuses) {
    const after = rowsOf(next, names, states, rows);
    assert.deepEqual(after, rowsOf(next, names, states));
    return ids(after.filter((row) => !rows.includes(row)));
  }
  assert.deepEqual(renewed(plan), []);
  assert.deepEqual(renewed(setExcluded(plan, [1], true)), [1]);
  assert.deepEqual(renewed(moveEntries(plan, [2], unassigned)), [2]);
  assert.deepEqual(renewed(plan, [{ id: "channel-1", name: "Renamed" }]), [1, 2, 3]);
  assert.deepEqual(renewed(plan, channels, { 3: { state: "done", item: "item-3" } }), [3]);
});
