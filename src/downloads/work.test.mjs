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
const {
  badgeOf,
  canOpen,
  describeChanges,
  describeStep,
  describeSteps,
  endOf,
  groupWork,
  waitsForSignIn,
} = await import("./work.ts");

/** Groups jobs of videos that are named after their IDs. */
function group({
  held = "abcdefgh".split(""),
  published = {},
  saves = {},
  chats = {},
  endedAt = [],
  ...rest
}) {
  return groupWork({
    videos: new Map(
      held.map((id) => [id, { id, title: id.toUpperCase(), published: published[id] ?? null }]),
    ),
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
  assert.deepEqual(phases(group({ held: ["a"], saves: { a: queued, gone: queued } })), [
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

test("a replay that failed too often is a problem that can be tried again", () => {
  const promotion = { state: "replayFailed", error: "HTTP Error 503" };
  const entries = group({ saves: { a: { promotion } } });
  const [{ lead }] = entries;
  assert.deepEqual([lead.phase, lead.label], ["problem", "영상 다운로드 실패"]);
  assert.equal(lead.reason, "다시보기를 다운로드하지 못했어요");
  assert.equal(lead.error, "HTTP Error 503");
  assert.deepEqual(lead.again, { kind: "save", quality: best });
  assert.equal(badgeOf(entries).alerts, 1);
});

test("a save of a station says that it is not saved and offers no other try", () => {
  const [{ lead }] = group({ saves: { a: failed("station") } });
  assert.equal(lead.state, "failed");
  assert.equal(lead.reason, "방송국(Station)은 저장하지 않아요");
  assert.equal(lead.again, undefined);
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

test("a chat that goes on after the video never passes its length", () => {
  const [entry] = group({ chats: { a: { state: "chat", reached: 7390, length: 7200 } } });
  assert.deepEqual([entry.lead.meter.value, entry.lead.meter.amount], [99, "2:00:00 / 2:00:00"]);
});

test("a video with several steps counts what the person needs to know first", () => {
  const done = { state: "done", segments: 1 };
  const broken = { state: "failed", failure: "decode" };
  const running = { state: "running", seconds: 1, total: 9 };
  const count = (save, transcript, summary) =>
    describeSteps(
      group({
        ...(save === "done" || save === "cancelled"
          ? { ended: [{ item: "a", chat: false, status: { state: save, quality: best }, at: 1 }] }
          : { saves: { a: save } }),
        transcripts: [run("a", transcript)],
        summaries: summary ? [run("a", summary)] : [],
      })[0],
    );
  assert.equal(count("done", running, queued), "작업 3개 중 1개 완료");
  assert.equal(count(failed("storage"), broken, queued), "작업 3개 중 2개 실패");
  assert.equal(count("done", broken, { state: "overview" }), "작업 3개 중 1개 진행 중");
  assert.equal(count("done", broken), "작업 2개 중 1개 완료");
  assert.equal(count(queued, queued), "작업 2개");
  assert.equal(count("done", done), "작업 2개");
  assert.equal(count("cancelled", done), "작업 2개 중 1개 완료");
  // A save that waits for a sign-in did not fail.
  const blocked = { state: "blocked", reason: "expired", detail: "" };
  assert.equal(count(blocked, broken), "작업 2개");
});

test("a video with one step names it where neither its state nor the default does", () => {
  const entries = group({
    saves: { a: downloading, b: queued },
    chats: { c: queued, d: failed("chatNetwork", null) },
    transcripts: [
      run("e", { state: "done", segments: 1 }),
      run("f", { state: "model", retrying: false, percent: 3 }),
    ],
  });
  assert.deepEqual(Object.fromEntries(entries.map((e) => [e.video.id, describeStep(e)])), {
    a: "1.0 / 2.5 GB",
    b: undefined,
    c: "채팅 다운로드",
    d: undefined,
    e: undefined,
    f: "스크립트 생성",
  });
});

test("a recording on its own opens for its gaps", () => {
  const recording = { state: "recording", started: "", delay: 0, part: 2, gaps: [] };
  const gaps = [{ from: 12, to: 3753 }];
  const [plain, gapped] = group({
    saves: { a: { recording }, b: { recording: { ...recording, gaps } } },
  });
  assert.deepEqual([canOpen(plain), canOpen(gapped)], [false, true]);
  assert.equal(describeSteps(gapped), "빠진 구간 1곳");
  assert.deepEqual(gapped.lead.gaps, ["0:12–1:02:33"]);
});

test("a recording names its delay only when it started late", () => {
  const delayed = (delay) => {
    const recording = { state: "recording", started: "", delay, part: 1, gaps: [] };
    return group({ saves: { a: { recording } } })[0].lead.delay;
  };
  assert.equal(delayed(12), "방송 시작 12초 뒤 녹화 시작");
  assert.deepEqual([delayed(0), delayed(-3), delayed(null)], [undefined, undefined, undefined]);
});

test("a scheduled recording says when it starts, until the start passed", () => {
  const minutes = (count) => new Date(Date.now() + count * 60_000).toISOString();
  const waits = (next) => ({ recording: { state: "waiting", next, said: null } });
  const entries = group({
    saves: {
      a: waits(minutes(58)),
      b: waits(null),
      // Looks come every 30 seconds by then, so the next one can come after the start.
      c: waits(minutes(1.2)),
      d: waits(minutes(1)),
      e: waits(null),
    },
    published: {
      a: { precision: "exact", at: minutes(60) },
      b: { precision: "exact", at: minutes(1) },
      c: { precision: "exact", at: minutes(1) },
      d: { precision: "exact", at: minutes(-5) },
      e: { precision: "day", on: "2099-01-01" },
    },
  });
  const says = Object.fromEntries(entries.map(({ video, lead }) => [video.id, lead.reason]));
  assert.match(says.a, /시작 예정$/);
  assert.match(says.b, /시작 예정$/);
  assert.match(says.c, /시작 예정$/);
  assert.equal(says.d, "라이브 시작을 기다려요");
  assert.equal(says.e, "라이브 시작을 기다려요");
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
    "A, 영상 다운로드 완료. A, 채팅 다운로드 실패. B, 영상 다운로드 시작",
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
  // The list keeps 20 cancelled saves of a queue that was emptied.
  const held = Array.from({ length: 1284 }, (_, index) => `v${index}`);
  const kept = held.slice(-20);
  assert.equal(
    describeChanges(
      group({ held, saves: Object.fromEntries(held.map((id) => [id, queued])) }),
      group({
        held,
        ended: kept.map((item) => ({ item, chat: false, status: cancelled, at: 1 })),
      }),
    ),
    "취소 1,284개",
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
