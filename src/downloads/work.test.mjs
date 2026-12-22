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
const { isOver, remember } = await import("./ended.ts");
const { createPace, describeLeft } = await import("./pace.ts");
const { badgeOf, describeChanges, endOf, groupWork, waitsForSignIn } = await import("./work.ts");

/** Groups jobs of videos that are named after their IDs. */
function group({ held = "abcdefgh", saves = {}, chats = {}, endedAt = [], ...rest }) {
  return groupWork({
    videos: new Map(held.split("").map((id) => [id, { id, title: id.toUpperCase() }])),
    saves: new Map(
      Object.entries(saves).map(([id, state]) => [id, "state" in state ? { save: state } : state]),
    ),
    chats: new Map(Object.entries(chats)),
    endedAt: new Map(endedAt),
    ended: [],
    singing: [],
    transcripts: [],
    summaries: [],
    ...rest,
  });
}
const queued = { state: "queued" };
const downloading = { state: "downloading", part: "video", received: 1.04e9, size: 2.5e9 };
const best = { kind: "best" };
const failed = (reason, quality = best) => ({ state: "failed", reason, detail: "", quality });
const run = (item, stage) => ({ item, stage });
const phases = (entries) => entries.map(({ video, lead }) => [video.id, lead.kind, lead.phase]);

test("a video is one entry with its steps in order, in the section of its most urgent step", () => {
  const entries = group({
    saves: { b: queued },
    chats: { a: { state: "chat", reached: 60, length: 240 } },
    ended: [{ item: "a", chat: false, status: { state: "done" }, at: 1 }],
    transcripts: [run("a", queued), run("b", { state: "failed", failure: "decode" })],
    summaries: [{ ...run("c", { state: "done", sentences: 4 }), regenerate: false }],
  });
  assert.deepEqual(phases(entries), [
    ["b", "transcript", "problem"],
    ["a", "chat", "running"],
    ["c", "summary", "done"],
  ]);
  assert.deepEqual(
    entries[1].steps.map(({ kind, phase }) => [kind, phase]),
    [
      ["save", "done"],
      ["chat", "running"],
      ["transcript", "waiting"],
    ],
  );
});

test("a video that the Archive no longer holds has no entry", () => {
  assert.deepEqual(phases(group({ held: "a", saves: { a: queued, gone: queued } })), [
    ["a", "save", "waiting"],
  ]);
});

test("the badge counts every kind of failure, and work only without one", () => {
  const work = { saves: { a: downloading, b: queued, c: { promotion: { state: "waiting" } } } };
  assert.deepEqual(badgeOf(group(work)), { alerts: 0, count: 2 });
  const broken = group({
    saves: {
      ...work.saves,
      d: { state: "blocked", reason: "expired", detail: "" },
      e: { recording: { state: "missed", reason: "ended" } },
    },
    chats: { f: failed("chatNetwork", null) },
    singing: [{ ...run("g", { state: "failed", failure: "model" }), version: null, duration: 9 }],
    summaries: [run("h", { state: "failed", failure: "model", problem: "key" })],
  });
  assert.deepEqual(badgeOf(broken), { alerts: 5, count: undefined });
});

test("the badge counts a video whose queued step is not the one its row speaks for", () => {
  const entries = group({
    saves: { a: { promotion: { state: "waiting" } }, b: { promotion: { state: "waiting" } } },
    chats: { a: queued },
  });
  assert.equal(entries[0].lead.for, "replay");
  assert.deepEqual(badgeOf(entries), { alerts: 0, count: 1 });
});

test("a video without a chat replay needs nothing", () => {
  const status = failed("noChatReplay", null);
  assert.ok(isOver(status) && !isOver(failed("chatNetwork", null)));
  const [entry] = group({ ended: [{ item: "a", chat: true, status, at: 7 }] });
  assert.deepEqual([entry.lead.phase, entry.lead.outcome, endOf(entry)], ["done", "absent", 7]);
});

test("one sign-in covers only the videos that need nothing else", () => {
  const blocked = { state: "blocked", reason: "expired", detail: "" };
  const entries = group({
    saves: { a: blocked, b: blocked, c: failed("storage") },
    transcripts: [run("b", { state: "failed", failure: "decode" })],
  });
  assert.deepEqual(
    entries.filter(waitsForSignIn).map(({ video }) => video.id),
    ["a"],
  );
});

test("a failed or cancelled save is asked for again at its own quality", () => {
  const quality = { kind: "height", height: 720 };
  const entries = group({
    saves: { a: failed("transient", quality), b: failed("unavailable") },
    ended: [{ item: "c", chat: false, status: { state: "cancelled", quality }, at: 1 }],
  });
  const again = Object.fromEntries(entries.map(({ video, lead }) => [video.id, lead.again]));
  assert.deepEqual(again, {
    a: { kind: "save", quality },
    b: undefined,
    c: { kind: "save", quality },
  });
});

test("problems that the settings fix lead there, and passing ones do not", () => {
  const summary = (item, problem) => run(item, { state: "failed", failure: "model", problem });
  const entries = group({
    saves: {
      a: { state: "blocked", reason: "signInRequired", detail: "" },
      b: failed("outdated"),
      c: failed("storage"),
    },
    summaries: [summary("d", "key"), summary("e", "busy")],
  });
  assert.deepEqual(
    entries.map(({ lead }) => lead.fix),
    ["setting-sign-in", "setting-tool", undefined, "setting-summary-model", undefined],
  );
});

test("the queue goes before later tries and replays, behind a broadcast that is about to start", () => {
  const entries = group({
    saves: {
      a: { promotion: { state: "waiting" } },
      b: { state: "retrying", reason: "limited", detail: "", at: null },
      c: queued,
      d: { recording: { state: "waiting", next: null, said: null } },
    },
  });
  assert.equal(entries.map(({ video }) => video.id).join(""), "dcba");
});

test("finished videos come latest first, and one that ended unseen last", () => {
  const summaries = ["a", "b", "c"].map((id) => run(id, { state: "done", sentences: 1 }));
  const entries = group({
    summaries,
    endedAt: [
      ["summary:a", undefined],
      ["summary:b", 5],
      ["summary:c", 9],
    ],
  });
  assert.deepEqual(entries.map(endOf), [9, 5, undefined]);
});

test("progress names its amount and what the time left goes by", () => {
  const steps = group({
    saves: { a: downloading, b: { ...downloading, size: null } },
    chats: { c: { state: "chat", reached: 2530, length: 4436 } },
  }).map(({ lead }) => lead.meter);
  assert.deepEqual(steps, [
    {
      value: 41,
      amount: "1.0 / 2.5 GB",
      pace: { part: "video", done: 1.04e9, total: 2.5e9 },
    },
    { value: null, amount: "1.0 GB" },
    {
      value: 57,
      amount: "42:10 / 1:13:56",
      pace: { part: "chat", done: 2530, total: 4436 },
    },
  ]);
});

test("a screen reader hears what changed, by name until there is too much", () => {
  const before = group({ saves: { a: downloading, b: queued } });
  const after = group({
    saves: { b: downloading, c: queued },
    chats: { a: failed("chatNetwork", null) },
    ended: [{ item: "a", chat: false, status: { state: "done" }, at: 1 }],
  });
  assert.equal(
    describeChanges(before, after),
    "A, 영상 저장 완료. A, 채팅 저장 실패. B, 영상 저장 시작",
  );
  assert.equal(describeChanges(after, after), "");
  const ids = "abcdefgh".split("");
  const cancelled = { state: "cancelled", quality: best };
  assert.equal(
    describeChanges(
      group({ saves: Object.fromEntries(ids.map((id) => [id, queued])) }),
      group({ ended: ids.map((item) => ({ item, chat: false, status: cancelled, at: 1 })) }),
    ),
    "취소 8개",
  );
});

test("many cancelled saves do not push out the finished ones", () => {
  const entry = (item, state) => ({ item, chat: false, status: { state }, at: 0 });
  let list = [];
  for (let index = 0; index < 25; index++) list = remember(list, entry(`d${index}`, "done"));
  for (let index = 0; index < 90; index++) list = remember(list, entry(`c${index}`, "cancelled"));
  const items = (state) => list.filter(({ status }) => status.state === state);
  assert.deepEqual([items("done").length, items("cancelled").length], [20, 20]);
  assert.equal(items("done")[0].item, "d24");
  // The same video again takes the place of its earlier end.
  list = remember(list, entry("d24", "cancelled"));
  assert.deepEqual([items("done").length, items("cancelled")[0].item], [19, "d24"]);
});

test("the time left follows the pace of the part that runs", () => {
  const pace = createPace();
  const second = 1000;
  for (let at = 0; at <= 2; at++) pace.note("save:a", "video", at * 10, at * second);
  assert.equal(pace.left("save:a", 100, 2 * second), undefined, "too early to tell");
  for (let at = 3; at <= 5; at++) pace.note("save:a", "video", at * 10, at * second);
  assert.equal(pace.left("save:a", 100, 5 * second), 5 * second);
  assert.equal(pace.left("save:a", 100, 60 * second), undefined, "stalled");
  pace.note("save:a", "audio", 1, 6 * second);
  assert.equal(pace.left("save:a", 9, 6 * second), undefined, "another part starts over");
});

test("slow work that moves a few times a minute still has a time left", () => {
  const pace = createPace();
  for (let done = 1; done <= 4; done++) pace.note("summary:a", "segments", done, done * 40_000);
  assert.equal(pace.left("summary:a", 9, 170_000), 190_000);
});

test("the time left reads in minutes and hours", () => {
  const minute = 60_000;
  assert.deepEqual(
    [0.3, 6.2, 60, 135].map((minutes) => describeLeft(minutes * minute)),
    ["1분 미만 남음", "약 6분 남음", "약 1시간 남음", "약 2시간 15분 남음"],
  );
});
