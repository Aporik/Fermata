import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createRoot, createSignal, flush } from "solid-js";

globalThis.window ??= globalThis;
const page = new EventTarget();
for (const method of ["addEventListener", "removeEventListener", "dispatchEvent"])
  globalThis[method] ??= page[method].bind(page);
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
const { createRecognition, followModel, recognitionView, reportWanted } =
  await import("./recognition.ts");

const model = (state) => ({ name: "speech", size: 600, memory: 1200, state });
const installed = model({ kind: "installed" });
const offer = (more) => ({ asked: false, percent: 0, askAt: null, ...more });
const working = { state: "working", percent: 34 };

test("each state of the captions shows one thing to do", () => {
  const show = (more) =>
    recognitionView({
      found: { rows: false, offer: offer(more.offer) },
      model: installed,
      on: true,
      starting: false,
      state: { state: "idle" },
      ...more.now,
    });
  const asked = (percent) => ({ asked: true, percent });
  const file = { kind: "downloading", retrying: true, percent: null };
  const table = [
    ["never asked", {}, { show: "offer" }],
    ["no model", { now: { model: model({ kind: "absent" }) } }, { show: "absent" }],
    [
      "no model for the rest",
      { offer: asked(34), now: { state: working, model: model({ kind: "absent" }) } },
      { show: "absent" },
    ],
    ["model comes", { now: { model: model(file) } }, { show: "downloading", size: 600, file }],
    ["model unread", { now: { model: undefined } }, undefined],
    ["stopped", { offer: { percent: 34 } }, { show: "rest" }],
    ["captions off", { offer: asked(34), now: { on: false, state: working } }, { show: "rest" }],
    ["just asked", { offer: asked(0), now: { starting: true } }, { show: "preparing" }],
    [
      "preparing",
      { offer: asked(0), now: { state: { state: "preparing" } } },
      { show: "preparing" },
    ],
    ["working", { offer: asked(20), now: { state: working } }, { show: "working", percent: 34 }],
    [
      "failed",
      { offer: asked(20), now: { state: { state: "failed", reason: "save" } } },
      { show: "failed", reason: "save" },
    ],
    ["some passed over", { offer: asked(99) }, { show: "rest" }],
    ["no speech", { offer: asked(100) }, { show: "silent" }],
    [
      "no speech, and the model is gone",
      { offer: asked(100), now: { model: model({ kind: "absent" }) } },
      { show: "silent" },
    ],
    [
      "all done",
      { now: { found: { rows: true, offer: offer(asked(100)) }, state: working } },
      undefined,
    ],
    [
      "made before, and nothing to offer",
      { now: { found: { rows: true, offer: null } } },
      undefined,
    ],
  ];
  for (const [name, now, view] of table) assert.deepEqual(show(now), view, name);
});

const settle = async () => {
  for (let turn = 0; turn < 3; turn++) {
    await new Promise(setImmediate);
    flush();
  }
};

/** A Watch page of the item `a`, with the player that reports for it. */
async function watch(t, { on = true, page = false, none = false, ...start } = {}) {
  const calls = [];
  const sent = [];
  const failures = [];
  const pc = {
    found: { rows: false, offer: none ? null : offer(start) },
    reads: 0,
    models: 0,
    tell: undefined,
  };
  const source = {
    read: async () => {
      pc.reads += 1;
      return structuredClone(pc.found);
    },
    ask: async (item) => {
      calls.push(["ask", item]);
      pc.found.offer.asked = true;
    },
    stop: async (item) => {
      calls.push(["stop", item]);
      pc.found.offer.asked = false;
    },
    want: async (wanted) => void sent.push(wanted),
    subscribe: async (listener) => {
      pc.tell = (event) => {
        listener(event);
        flush();
      };
      listener({ kind: "state", item: null, state: { state: "idle" } });
    },
  };
  const [bar, setBar] = createSignal({
    item: "a",
    clock: { on: "item" },
    alone: null,
    version: "v",
  });
  const [captions, setCaptions] = createSignal(on);
  const [second, setSecond] = createSignal(3);
  const made = createRoot((dispose) => {
    const recognition = createRecognition({
      bar,
      source: () => source,
      model: async () => {
        pc.models += 1;
        return installed;
      },
      on: captions,
      turnOn: () => setCaptions(true),
      fail: (error) => failures.push(error),
    });
    reportWanted(() => recognition, second);
    if (page) followModel(() => recognition);
    return { recognition, dispose };
  });
  t.after(made.dispose);
  flush();
  await settle();
  const state = (state, item = "a") =>
    pc.tell({ kind: "state", item: state.state === "idle" ? null : item, state });
  return {
    ...made,
    pc,
    source,
    calls,
    sent,
    failures,
    state,
    setBar,
    setCaptions,
    setSecond,
    captions,
  };
}

test("a press asks, turns captions on and shows the work from its start to its end", async (t) => {
  const { recognition, pc, calls, sent, state, captions } = await watch(t, { on: false });
  const shown = () => recognition.view()?.show;
  assert.equal(shown(), "offer");
  assert.deepEqual(sent, []);

  const pressed = recognition.make();
  flush();
  assert.equal(shown(), "preparing");
  assert.equal(captions(), true);
  await pressed;
  await settle();
  assert.deepEqual(calls, [["ask", "a"]]);
  assert.deepEqual(sent, [{ item: "a", alone: null, at: 3 }]);
  assert.equal(shown(), "preparing");

  state({ state: "preparing" });
  state(working);
  assert.equal(shown(), "working");
  // The button to go on never shows between the last part and what it changed.
  pc.found = { rows: true, offer: offer({ asked: true, percent: 100 }) };
  state({ state: "idle" });
  assert.equal(shown(), "working");
  await settle();
  assert.equal(shown(), undefined);
  assert.equal(recognition.rows(), true);
});

test("stopping keeps what is made, and a failure can be tried again", async (t) => {
  const { recognition, pc, calls, state } = await watch(t, { asked: true });
  const shown = () => recognition.view()?.show;
  // An item asked for before goes on by itself.
  assert.equal(shown(), "preparing");
  state(working);
  pc.found.offer.percent = 34;
  const stopped = recognition.stop();
  flush();
  assert.equal(shown(), "rest");
  await stopped;
  state({ state: "idle" });
  await settle();
  assert.equal(shown(), "rest");

  await recognition.make();
  state({ state: "failed", reason: "sound" });
  assert.equal(shown(), "failed");
  const again = recognition.make();
  flush();
  assert.equal(shown(), "preparing");
  await again;
  assert.deepEqual(
    calls.map(([call]) => call),
    ["stop", "ask", "ask"],
  );
});

test("a press that fails tells why and shows what the item has", async (t) => {
  const { recognition, source, failures } = await watch(t);
  const error = new Error("the Archive is disconnected");
  source.ask = () => Promise.reject(error);
  await recognition.make();
  await settle();
  assert.deepEqual(failures, [error]);
  assert.equal(recognition.view()?.show, "offer");
});

test("rows of the item are read again, and those of another are not", async (t) => {
  const { recognition, pc } = await watch(t, { asked: true });
  pc.found = { rows: true, offer: offer({ asked: true, percent: 20 }) };
  pc.tell({ kind: "rows", item: "b" });
  await settle();
  assert.equal(recognition.made(), 0);
  assert.equal(recognition.rows(), false);
  pc.tell({ kind: "rows", item: "a" });
  await settle();
  assert.equal(recognition.made(), 1);
  assert.equal(recognition.rows(), true);
  // YouTube's own captions came.
  pc.found = { rows: false, offer: null };
  pc.tell({ kind: "rows", item: "a" });
  await settle();
  assert.equal(recognition.offered(), false);
  assert.equal(recognition.view(), undefined);
});

test("what plays is wanted each second while captions show", async (t) => {
  const { sent, setSecond, setCaptions, setBar, dispose } = await watch(t, { asked: true });
  const last = () => sent.splice(0);
  assert.deepEqual(last(), [{ item: "a", alone: null, at: 3 }]);
  setSecond(4);
  flush();
  assert.deepEqual(last(), [{ item: "a", alone: null, at: 4 }]);

  setCaptions(false);
  flush();
  assert.deepEqual(last(), [null]);
  setSecond(5);
  flush();
  assert.deepEqual(last(), []);
  setCaptions(true);
  flush();
  assert.deepEqual(last(), [{ item: "a", alone: null, at: 5 }]);

  dispatchEvent(new Event("fermata-hidden"));
  flush();
  setSecond(6);
  flush();
  assert.deepEqual(last(), [null]);
  dispatchEvent(new Event("fermata-shown"));
  flush();
  assert.deepEqual(last(), [{ item: "a", alone: null, at: 6 }]);

  // A version alone plays in its own seconds.
  setBar((now) => ({ ...now, alone: "w" }));
  flush();
  await settle();
  assert.deepEqual(last().at(-1), { item: "a", alone: "w", at: 6 });
  dispose();
  assert.deepEqual(last(), [null]);
});

test("a page that goes after the next one came leaves the next one's work", async (t) => {
  const old = await watch(t, { asked: true });
  const next = await watch(t, { asked: true });
  old.sent.length = 0;
  old.dispose();
  assert.deepEqual(old.sent, []);
  next.dispose();
  assert.equal(next.sent.at(-1), null);
});

test("a planned ask shows in every state, and its time is read again once it comes", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: Date.parse("2027-01-02T08:00:00Z") });
  const askAt = "2027-01-02T09:00:00Z";
  const next = "2027-01-02T12:00:00Z";
  const { recognition, pc, setBar, dispose } = await watch(t, { asked: true, percent: 100, askAt });
  const pass = async (minutes) => {
    for (let minute = 0; minute < minutes; minute++) t.mock.timers.tick(60_000);
    flush();
    await settle();
  };
  // Also where nothing is left to do.
  assert.equal(recognition.askAt(), askAt);
  const before = pc.reads;
  await pass(59);
  assert.equal(recognition.askAt(), askAt);
  assert.equal(pc.reads, before);

  pc.found.offer.askAt = next;
  await pass(1);
  assert.equal(pc.reads, before + 1);
  assert.equal(recognition.askAt(), next);

  // An answer that still names the time that came shows nothing, and asks for no other.
  await pass(180);
  assert.equal(recognition.askAt(), null);
  await pass(10);
  assert.equal(pc.reads, before + 2);

  // Other media leaves no timer behind.
  pc.found.offer.askAt = "2027-01-02T13:00:00Z";
  setBar((now) => ({ ...now, alone: "w" }));
  flush();
  await settle();
  assert.equal(recognition.askAt(), pc.found.offer.askAt);
  pc.found.offer.askAt = null;
  setBar((now) => ({ ...now, alone: null }));
  flush();
  await settle();
  const last = pc.reads;
  await pass(120);
  assert.equal(pc.reads, last);
  dispose();
});

test("a language can be chosen while captions show or are still to come", async (t) => {
  for (const [start, rows, expected] of [
    [{}, false, false],
    [{ asked: true }, false, true],
    [{ asked: true, percent: 99 }, false, true],
    [{ percent: 34 }, true, true],
    // Nobody speaks, and the ask can still be there.
    [{ asked: true, percent: 100 }, false, false],
    [{ asked: true, percent: 100 }, true, true],
  ]) {
    const { recognition, pc } = await watch(t, start);
    pc.found.rows = rows;
    pc.tell({ kind: "rows", item: "a" });
    await settle();
    assert.equal(recognition.expected(), expected, JSON.stringify([start, rows]));
  }
});

test("the model is read only for an item with an offer", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { pc } = await watch(t, { page: true, none: true });
  t.mock.timers.tick(5000);
  await settle();
  assert.equal(pc.models, 0);

  pc.found.offer = offer();
  pc.tell({ kind: "rows", item: "a" });
  await settle();
  const first = pc.models;
  assert.ok(first > 0);
  t.mock.timers.tick(3000);
  assert.equal(pc.models, first + 3);

  pc.found.offer = null;
  pc.tell({ kind: "rows", item: "a" });
  await settle();
  t.mock.timers.tick(3000);
  assert.equal(pc.models, first + 3);
});
