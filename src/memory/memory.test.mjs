import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createRoot, createSignal, flush } from "solid-js";

globalThis.window ??= globalThis;
globalThis.window.navigation ??= { currentEntry: { key: "test" } };
// The tray tells the page through its window's events.
const page = new EventTarget();
for (const method of ["addEventListener", "removeEventListener", "dispatchEvent"])
  globalThis[method] ??= page[method].bind(page);
/** The one sound of a player under test. */
let audio;
globalThis.Audio = class extends EventTarget {
  src = null;
  paused = true;
  constructor() {
    super();
    audio = this;
  }
  getAttribute() {
    return this.src;
  }
  removeAttribute() {
    this.src = null;
  }
  load() {}
  pause() {
    this.paused = true;
  }
  async play() {
    this.paused = false;
  }
};

// The app's modules name their imports without extensions, as the bundler resolves them.
registerHooks({
  resolve(specifier, context, next) {
    // Errors go to toasts, which need a page.
    if (specifier.endsWith("components/error-text"))
      return { url: "data:text/javascript,export const toastError = () => {}", shortCircuit: true };
    // Its styles need the bundler.
    if (specifier.endsWith("/page-change"))
      return { url: "data:text/javascript,export const onArrived = () => {}", shortCircuit: true };
    try {
      return next(specifier, context);
    } catch (error) {
      if (!specifier.startsWith(".")) throw error;
      return next(`${specifier}.ts`, context);
    }
  },
});

const { soundAt, spansOf } = await import("./clock.ts");
const rows = await import("./rows.ts");
const { appendNote } = await import("./source.ts");
const { createLatest } = await import("./latest.ts");
const { createPreviewPlayer } = await import("./player.ts");
const { createMemory } = await import("./memory.ts");
const { indexingBar, signInNotice } = await import("./work.ts");

const settle = async () => {
  for (let turn = 0; turn < 4; turn++) {
    flush();
    await new Promise((resolve) => setImmediate(resolve));
  }
  flush();
};

const broadcast = { item: "5", title: "Radio", date: "2026-03-02", hasMedia: true };
const line = (startS, text, extra = {}) => ({
  startS,
  endS: startS + 5,
  text,
  textKo: null,
  afterSong: null,
  beforeSong: null,
  ...extra,
});

test("a live recording plays from the file that holds each part of the broadcast", () => {
  const spans = spansOf({
    version: "a",
    program: {
      length: 3700,
      pieces: [
        { start: 751, end: 2000, version: "a", at: 0, sound: null },
        { start: 2060, end: 3700, version: "b", at: 30, sound: { version: "c", at: 5 } },
      ],
    },
  });
  const at = (seconds) => {
    const found = soundAt(spans, seconds);
    return found && [found.span.version, found.file];
  };
  assert.deepEqual(at(800), ["a", 49]);
  // The recording began late, and later missed a minute.
  assert.deepEqual(at(0), ["a", 0]);
  assert.deepEqual(at(2030), ["c", 5]);
  // An excerpt sounds over a silent picture.
  assert.deepEqual(at(2070), ["c", 15]);
  assert.equal(at(3700), undefined);
});

test("a lone version plays on its own clock, and an unsaved item has no sound", () => {
  assert.equal(soundAt(spansOf({ version: "a", program: null }), 90).file, 90);
  assert.deepEqual(spansOf({ version: null, program: null }), []);
});

test("broadcasts narrow to a song, and a search shows its hits or where they fall", () => {
  const streams = [
    { ...broadcast, item: "1", songs: ["rain"] },
    { ...broadcast, item: "2", songs: [] },
  ];
  const keys = (found, options) => rows.rowsOf(found, options).map(({ key }) => key);
  const listed = { kind: "streams", streams };
  assert.deepEqual(keys(listed, { spread: false }), ["1", "2"]);
  assert.deepEqual(keys(listed, { song: "rain", spread: false }), ["1"]);
  const hit = { ...broadcast, chunkIdx: 3, lineIdx: 14, line: line(90, "hi") };
  const search = {
    kind: "search",
    results: { hits: [hit], streams: [{ ...broadcast, cells: [] }] },
  };
  assert.equal(rows.rowsOf(search, { spread: false })[0].kind, "hit");
  assert.equal(rows.rowsOf(search, { spread: true })[0].kind, "spread");
});

test("the arrow keys stop at both ends of the list", () => {
  const list = [{ key: "a" }, { key: "b" }, { key: "c" }];
  const beside = (key, delta) => rows.rowBeside(list, key, delta)?.key;
  assert.equal(beside("a", 1), "b");
  assert.equal(beside("a", -1), "a");
  assert.equal(beside("c", 1), "c");
  assert.equal(rows.rowBeside([], undefined, 1), undefined);
});

test("a hit opens a minute on both sides of its line, and a strip its best five minutes", () => {
  const hit = { ...broadcast, startS: 80, line: line(90, "hi", { textKo: "안녕" }) };
  const scene = rows.sceneOf({ key: "h", kind: "hit", hit });
  assert.deepEqual([scene.at, scene.center, scene.reach], [90, 90, 60]);
  assert.equal(scene.said.textKo, "안녕");
  const cells = [0, 0.4, 1, 0.2].map((intensity, index) => ({ startS: index * 300, intensity }));
  const row = { key: "5", kind: "spread", stream: { ...broadcast, cells } };
  const best = rows.sceneOf(row);
  assert.deepEqual([best.at, best.center, best.reach], [600, 750, 150]);
  assert.equal(rows.sceneOf(row, 300).at, 300);
});

test("the script shows its songs between the lines", () => {
  const lines = [line(100, "before"), line(160, "after")];
  const songs = [20, 130].map((startS) => ({ key: `s${startS}`, title: "Rain", startS }));
  const script = rows.scriptOf({ lines, songs, readAloud: [] });
  assert.deepEqual(
    script.map(({ kind, start }) => [kind, start]),
    [
      ["song", 20],
      ["line", 100],
      ["song", 130],
      ["line", 160],
    ],
  );
  assert.equal(rows.lineAt(lines, 159.97).text, "after");
  assert.equal(rows.lineAt(lines, 120).text, "before");
  assert.equal(rows.lineAt(lines, 10), undefined);
});

test("a highlight says what was said, once, and never a bare count", () => {
  const moment = (kind, tS, label, quote) => ({ kind, tS, label, quote, quoteKo: null });
  const found = rows.highlightsOf([
    moment("announcement", 10, "発表", "A concert in May"),
    moment("reaction_peak", 20, "58", "A concert in May"),
    moment("reaction_peak", 30, "41", ""),
    moment("summary_topic", 50, "Concerts", ""),
  ]);
  assert.deepEqual(
    found.map(({ at, said }) => [at, said.text]),
    [[10, "A concert in May"]],
  );
});

test("a highlight tells what it is about beside what was said", () => {
  const moment = (kind, label, quote, songTitle = null) => ({
    kind,
    tS: 10,
    label,
    quote,
    quoteKo: null,
    songTitle,
  });
  const found = rows.highlightsOf([
    moment("fan_stamp", "The lost umbrella", "I left it on a train"),
    // A topic without talk near it quotes itself.
    moment("fan_stamp", "The new desk", "The new desk"),
    moment("song_talk", "연습이 길었어요", "I practiced for weeks", "Rain"),
    moment("qa", "Do you like tea?", "I drink it daily"),
    // The same question may get another answer.
    moment("qa", "Do you like tea?", "Still daily"),
    moment("announcement", "発表", "A concert in May"),
    moment("reaction_peak", "58", "The cat came in"),
  ]);
  assert.deepEqual(
    found.map(({ label, about, said }) => [label, about?.text, about?.lang, said?.text]),
    [
      ["팬 표시", "The lost umbrella", "ja", "I left it on a train"],
      ["팬 표시", "The new desk", "ja", undefined],
      ["노래 곁의 말 · ♪ Rain", "연습이 길었어요", undefined, "I practiced for weeks"],
      ["질문·답변", "Do you like tea?", "ja", "I drink it daily"],
      ["질문·답변", "Do you like tea?", "ja", "Still daily"],
      ["공지", undefined, undefined, "A concert in May"],
      ["채팅 반응", undefined, undefined, "The cat came in"],
    ],
  );
});

test("a moment of any kind opens the script where it was said", () => {
  for (const kind of ["fan_stamp", "song_talk", "qa", "announcement", "reaction_peak"]) {
    const moment = { ...broadcast, kind, tS: 90, label: "x", quote: "hi", quoteKo: "안녕" };
    const [row] = rows.rowsOf({ kind: "moments", moments: [moment] }, { spread: false });
    const scene = rows.sceneOf(row);
    assert.deepEqual([scene.at, scene.center, scene.said.textKo], [90, 90, "안녕"]);
  }
});

test("every line that reads a chat message has it, and no line around it", () => {
  const lines = [4, 5, 6, 7].map((idx) => ({ ...line(idx * 10, `line ${idx}`), idx }));
  const read = (lineIdx, endLineIdx, chatText) => ({ lineIdx, endLineIdx, chatText });
  const readAloud = [read(2, 4, "early"), read(5, 6, "long"), read(6, 6, "short")];
  assert.deepEqual(
    rows
      .scriptOf({ lines, songs: [], readAloud })
      .map(({ line, read }) => [line.idx, read.map(({ chatText }) => chatText)]),
    [
      [4, ["early"]],
      [5, ["long"]],
      [6, ["long", "short"]],
      [7, []],
    ],
  );
});

test("a broadcast offers its read chat from three messages on, and songs from one", () => {
  const panes = (messages, songs) =>
    rows
      .panesOf({ readAloud: Array(messages).fill({}), songs: Array(songs).fill({}) })
      .map(({ label }) => label);
  assert.deepEqual(panes(2, 0), ["핵심"]);
  assert.deepEqual(panes(2, 1), ["핵심", "노래"]);
  assert.deepEqual(panes(3, 0), ["핵심", "읽은 채팅"]);
});

test("a line names the song it follows or leads to", () => {
  assert.equal(rows.songBeside({ afterSong: "k", beforeSong: null }, "Rain"), "Rain 직후");
  assert.equal(rows.songBeside({ afterSong: null, beforeSong: "k" }, "Rain"), "Rain 직전");
  assert.equal(rows.songBeside({ afterSong: "k", beforeSong: null }, null), undefined);
});

test("Watch opens at the moment, online where nothing is saved", () => {
  assert.equal(rows.watchHref(broadcast), "#play/5");
  assert.equal(rows.watchHref(broadcast, 754.8), "#play/5@754");
  assert.equal(rows.watchHref({ ...broadcast, hasMedia: false }, 754), "#play/5/online@754");
});

test("periods offer the last days and each month with a broadcast", () => {
  assert.deepEqual(
    rows.periodsOf([{ year: 2026, month: 3, count: 2 }]).map(({ label }) => label),
    ["전체", "최근 7일", "최근 30일", "2026년 3월"],
  );
});

test("a note goes on a line of its own, below what the person wrote", async () => {
  let notes = "";
  const organize = {
    userWork: async () => ({ notes }),
    setNotes: async (_, next) => {
      notes = next;
    },
  };
  const said = { text: "hello", textKo: "반가운\n인사" };
  await appendNote(organize, "5", rows.noteLine(754.2, said));
  assert.equal(notes, "12:34 반가운 인사");
  notes = "Mine";
  await appendNote(organize, "5", rows.noteLine(3605, { text: "hello", textKo: null }));
  assert.equal(notes, "Mine\n1:00:05 hello");
  notes = "Mine\n";
  await appendNote(organize, "5", "0:09 bye");
  assert.equal(notes, "Mine\n0:09 bye");
});

/** A read whose answers the test gives, in the order they were asked. */
async function latest(t, first, alike) {
  const reads = [];
  const made = createRoot((dispose) => {
    const [asked, ask] = createSignal(first);
    const read = () => new Promise((resolve, reject) => reads.push({ resolve, reject }));
    return { dispose, ask, latest: createLatest(asked, read, alike) };
  });
  t.after(made.dispose);
  await settle();
  return {
    reads,
    seen: () => [made.latest.value(), made.latest.error()],
    ask: async (question) => {
      made.ask(question);
      await settle();
    },
    reload: async () => {
      made.latest.reload();
      await settle();
    },
    answer: async (at, value) => {
      reads[at].resolve(value);
      await settle();
    },
    refuse: async (at) => {
      reads[at].reject("no");
      await settle();
    },
  };
}

test("nothing shows of an answer or a failure once nothing or something else is asked", async (t) => {
  const r = await latest(t, "a");
  await r.answer(0, "A");
  assert.deepEqual(r.seen(), ["A", undefined]);
  await r.ask("b");
  assert.deepEqual(r.seen(), [undefined, undefined]);
  await r.refuse(1);
  assert.deepEqual(r.seen(), [undefined, "no"]);
  await r.ask(undefined);
  assert.deepEqual(r.seen(), [undefined, undefined]);
  await r.ask("b");
  assert.deepEqual(r.seen(), [undefined, undefined]);
  await r.refuse(2);
  await r.ask("c");
  assert.deepEqual(r.seen(), [undefined, undefined]);
  await r.ask(undefined);
  await r.answer(3, "C");
  assert.deepEqual(r.seen(), [undefined, undefined]);
});

test("an answer stays for a question alike, and beside a failure to read it again", async (t) => {
  const alike = (a, b) => a.list === b.list;
  const r = await latest(t, { list: "x", days: 7 }, alike);
  await r.answer(0, "week");
  // An equal question is not a new one.
  await r.ask({ list: "x", days: 7 });
  assert.equal(r.reads.length, 1);
  await r.reload();
  await r.refuse(1);
  assert.deepEqual(r.seen(), ["week", "no"]);
  await r.ask(undefined);
  assert.deepEqual(r.seen(), [undefined, undefined]);
  // Coming back shows what was read, not that it failed.
  await r.ask({ list: "x", days: 7 });
  assert.deepEqual(r.seen(), ["week", undefined]);
  await r.ask({ list: "x", days: 30 });
  assert.deepEqual(r.seen(), ["week", undefined]);
  await r.refuse(3);
  assert.deepEqual(r.seen(), [undefined, "no"]);
  await r.ask({ list: "y", days: 30 });
  assert.deepEqual(r.seen(), [undefined, undefined]);
});

test("the preview stops and lets go of its broadcast once there is no place to start", async (t) => {
  const { player, setStart, dispose } = createRoot((dispose) => {
    const [start, setStart] = createSignal({ broadcast, at: 90 });
    const source = () => ({
      playable: async () => ({ version: "v", program: null }),
      mediaUrl: (item) => `media/${item}`,
    });
    return { dispose, setStart, player: createPreviewPlayer({ source, start }) };
  });
  t.after(dispose);
  await settle();
  player.toggle();
  await settle();
  assert.deepEqual([audio.src, audio.paused, player.playing()], ["media/5", false, true]);
  setStart(undefined);
  await settle();
  assert.deepEqual([audio.src, audio.paused, player.playing()], [null, true, false]);
  assert.equal(player.broadcast(), undefined);
  assert.equal(player.seconds(), 0);
  // Nothing is left to play.
  player.toggle();
  await settle();
  assert.deepEqual([audio.src, player.playing()], [null, false]);
  setStart({ broadcast: { ...broadcast, item: "6" }, at: 10 });
  await settle();
  assert.deepEqual([player.broadcast().item, player.seconds(), player.playing()], ["6", 10, false]);
});

test("closing the window to the tray pauses the preview where it was", async (t) => {
  const { player, dispose } = createRoot((dispose) => {
    const source = () => ({
      playable: async () => ({ version: "v", program: null }),
      mediaUrl: (item) => `media/${item}`,
    });
    return {
      dispose,
      player: createPreviewPlayer({ source, start: () => ({ broadcast, at: 90 }) }),
    };
  });
  t.after(dispose);
  await settle();
  player.toggle();
  await settle();
  dispatchEvent(new Event("fermata-hidden"));
  await settle();
  assert.deepEqual([audio.src, audio.paused, player.playing()], ["media/5", true, false]);
  assert.equal(player.seconds(), 90);
});

/** The memory of a channel whose source answers as `answers` says. */
async function memoryOf(t, answers, channel = () => "studio") {
  const overview = {
    indexed: 1,
    embedded: 0,
    qaCount: 0,
    songTalkCount: 0,
    terms: [{ term: "snow", streams: 1, count: 2 }],
    embeddingModel: { state: "notInstalled", size: 1 },
    indexing: { running: false, stage: "syncing", total: 0, done: 0 },
    fetching: { running: false, fetched: 0, skippedSignIn: 0 },
  };
  const source = {
    overview: async () => overview,
    streams: async () => [{ ...broadcast, songs: [], terms: [] }],
    moments: async () => [],
    search: async () => ({ hits: [], streams: [], semantic: false }),
    termAppearances: async () => [],
    playable: async () => ({ version: "v", program: null }),
    mediaUrl: (item) => `media/${item}`,
    index: async () => {},
    ...answers(overview),
  };
  const made = createRoot((dispose) => ({
    dispose,
    memory: createMemory({ channel, source: () => source }),
  }));
  t.after(made.dispose);
  await settle();
  return made.memory;
}

test("a search that finds nothing ends the preview", async (t) => {
  const memory = await memoryOf(t, () => ({}));
  memory.player.toggle();
  await settle();
  assert.equal(audio.paused, false);
  memory.search("nowhere");
  await settle();
  assert.deepEqual(memory.rows(), []);
  assert.deepEqual([audio.paused, memory.player.broadcast()], [true, undefined]);
  memory.search("");
});

test("a word starts the preview where it was said first, and nowhere when it was not", async (t) => {
  const said = [
    { ...broadcast, item: "7", lineIdx: 3, line: line(40, "snow") },
    { ...broadcast, item: "8", lineIdx: 1, line: line(5, "snow") },
  ];
  const memory = await memoryOf(t, () => ({
    termAppearances: async (_, __, { period }) => (period === "all" ? said : []),
  }));
  memory.setBrowse("terms");
  await settle();
  assert.deepEqual([memory.player.broadcast()?.item, memory.player.seconds()], ["7", 40]);
  memory.player.toggle();
  await settle();
  assert.equal(audio.paused, false);
  memory.setPeriod({ last_days: 7 });
  await settle();
  assert.deepEqual([audio.paused, memory.player.broadcast()], [true, undefined]);
  memory.setPeriod("all");
  memory.setBrowse("streams");
});

test("a failed list says nothing about another list", async (t) => {
  const memory = await memoryOf(t, () => ({
    streams: async () => {
      throw new Error("lost");
    },
  }));
  assert.equal(memory.found.error()?.message, "lost");
  memory.setBrowse("terms");
  await settle();
  assert.equal(memory.found.error(), undefined);
  assert.deepEqual(
    memory.rows().map(({ key }) => key),
    ["snow"],
  );
  memory.setBrowse("streams");
});

test("a look that fails during a run does not end the looks", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let looks = 0;
  const memory = await memoryOf(t, (overview) => ({
    overview: async () => {
      looks++;
      if (looks === 2 || looks === 3) throw new Error("busy");
      return { ...overview, indexing: { ...overview.indexing, running: looks < 4 } };
    },
  }));
  for (const expected of [2, 3, 4, 4]) {
    t.mock.timers.tick(1200);
    await settle();
    assert.equal(looks, expected);
  }
  assert.equal(memory.overview.value().indexing.running, false);
  assert.equal(memory.overview.error(), undefined);
});

test("a run that ends before anyone looks still reads the lists again", async (t) => {
  let title = "눈";
  const memory = await memoryOf(t, () => ({
    streams: async () => [{ ...broadcast, title, songs: [], terms: [] }],
  }));
  assert.equal(memory.current().stream.title, "눈");
  title = "첫눈";
  memory.index();
  await settle();
  assert.equal(memory.current().stream.title, "첫눈");
});

test("a run counts broadcasts only while it gives them vectors", () => {
  const bar = (stage, done, total) => {
    const { label, value } = indexingBar({ running: true, stage, done, total });
    return [label, value];
  };
  assert.deepEqual(bar("syncing", 0, 0), ["정리 중", null]);
  assert.deepEqual(bar("embedding", 0, 0), ["정리 중", null]);
  assert.deepEqual(bar("embedding", 3, 12), ["3 / 12", 25]);
  // The count of the stage before stays full.
  assert.deepEqual(bar("song_talk", 12, 12), ["노래 곁의 말 찾는 중", null]);
});

test("an ended fetch tells how many broadcasts need an account with access", () => {
  assert.match(signInNotice({ running: false, skippedSignIn: 3 }), /로그인.* 3개/);
  assert.equal(signInNotice({ running: true, skippedSignIn: 3 }), undefined);
  assert.equal(signInNotice({ running: false, skippedSignIn: 0 }), undefined);
});

test("questions show from five on and song talk from one, in the list and in a search", () => {
  const offered = (counts) => [
    rows.browsesOf(counts).map(({ value }) => value),
    rows.scopesOf(counts).map(({ value }) => value),
  ];
  assert.deepEqual(offered({ qaCount: 4, songTalkCount: 0 }), [
    ["streams", "announcements", "terms"],
    ["all", "announcement"],
  ]);
  assert.deepEqual(offered({ qaCount: 5, songTalkCount: 1 }), [
    ["streams", "qa", "song_talk", "announcements", "terms"],
    ["all", "qa", "song_talk", "announcement"],
  ]);
});

test("a channel without questions shows its broadcasts and searches everything", async (t) => {
  const [channel, setChannel] = createSignal("talkative");
  const asked = [];
  const memory = await memoryOf(
    t,
    (overview) => ({
      overview: async (id) => ({ ...overview, qaCount: id === "talkative" ? 5 : 4 }),
      moments: async (id, { moment }) => {
        asked.push(["moments", id, moment]);
        return [];
      },
      search: async (id, _, { moment }) => {
        asked.push(["search", id, moment]);
        return { hits: [], streams: [], semantic: false };
      },
    }),
    channel,
  );
  memory.setBrowse("qa");
  memory.setScope("qa");
  await settle();
  assert.equal(memory.browse(), "qa");
  setChannel("quiet");
  await settle();
  assert.deepEqual([memory.browse(), memory.scope()], ["streams", "all"]);
  assert.equal(memory.current().kind, "stream");
  memory.search("tea");
  await settle();
  setChannel("talkative");
  await settle();
  assert.deepEqual(asked, [
    ["moments", "talkative", "qa"],
    ["search", "quiet", null],
    ["search", "talkative", "qa"],
  ]);
  memory.search("");
  memory.setBrowse("streams");
  memory.setScope("all");
});

test("fetched captions refresh the lists while the fetch runs, until it is cancelled", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let fetching = { running: false, fetched: 0 };
  let looks = 0;
  const asked = [];
  const memory = await memoryOf(t, (overview) => ({
    overview: async () => {
      looks++;
      return { ...overview, fetching };
    },
    streams: async () => [{ ...broadcast, title: `${fetching.fetched}`, songs: [], terms: [] }],
    fetchCaptions: async (channel) => {
      asked.push(["fetch", channel]);
      fetching = { running: true, fetched: 0 };
    },
    cancelCaptionFetch: async (channel) => {
      asked.push(["cancel", channel]);
      fetching = { ...fetching, running: false };
    },
  }));
  const look = async () => {
    t.mock.timers.tick(1200);
    await settle();
  };
  await look();
  assert.equal(looks, 1);
  memory.fetchCaptions();
  await settle();
  assert.equal(memory.overview.value().fetching.running, true);
  fetching = { running: true, fetched: 2 };
  await look();
  assert.equal(memory.current().stream.title, "2");
  memory.cancelCaptionFetch();
  await settle();
  assert.equal(memory.overview.value().fetching.running, false);
  const last = looks;
  await look();
  assert.equal(looks, last);
  assert.deepEqual(asked, [
    ["fetch", "studio"],
    ["cancel", "studio"],
  ]);
});

/** A search with two hits, whose summaries the test answers in the order they were asked. */
async function summaryOf(t, { canSummarize = true, channel, search } = {}) {
  const asked = [];
  const cancelled = [];
  let summarizes = canSummarize;
  const hit = (item, startS) => ({
    ...broadcast,
    item,
    chunkIdx: 0,
    lineIdx: 0,
    line: line(startS, `hit ${item}`),
  });
  const memory = await memoryOf(
    t,
    (overview) => ({
      overview: async () => ({ ...overview, canSummarize: summarizes }),
      search: async (_, query) => {
        await search?.(query);
        return {
          hits: query === "nowhere" ? [] : [hit("5", 90), hit("6", 200)],
          streams: [],
          semantic: false,
        };
      },
      summarizeSearch: (channel, query, filter) =>
        new Promise((resolve, reject) => asked.push({ channel, query, filter, resolve, reject })),
      cancelRag: async (channel) => {
        cancelled.push(channel);
        throw new Error("gone");
      },
    }),
    channel,
  );
  t.after(() => {
    memory.search("");
    memory.setPeriod("all");
    flush();
  });
  memory.search("tea");
  await settle();
  return {
    memory,
    asked,
    cancelled,
    /** The model that could sum up goes away. */
    lose: () => {
      summarizes = false;
    },
    ask: async () => {
      void memory.summary.ask();
      await settle();
    },
    finish: async (at, answer) => {
      asked[at].resolve(answer);
      await settle();
    },
    fail: async (at, error) => {
      asked[at].reject(error);
      await settle();
    },
    place: () => [
      memory.scene().broadcast.item,
      memory.scene().at,
      memory.player.broadcast().item,
      memory.player.seconds(),
    ],
  };
}

const citation = (n, item, startS) => ({
  ...broadcast,
  n,
  item,
  startS,
  quote: `quote ${n}`,
  quoteKo: null,
});
const answer = {
  status: "done",
  bullets: [{ claim: "Tea was served.", cites: [1, 2] }],
  citations: [citation(1, "5", 90), citation(2, "8", 640)],
  estimated: true,
};

test("a search is summed up only where a model can and something was found", async (t) => {
  const without = await summaryOf(t, { canSummarize: false });
  assert.equal(without.memory.summary.offered(), false);
  await without.ask();
  assert.deepEqual([without.asked.length, without.memory.summary.state().kind], [0, "idle"]);

  const s = await summaryOf(t);
  assert.equal(s.memory.summary.offered(), true);
  s.memory.search("nowhere");
  await settle();
  assert.equal(s.memory.summary.offered(), false);
  await s.ask();
  s.memory.search("");
  await settle();
  assert.equal(s.memory.summary.offered(), false);
  await s.ask();
  assert.equal(s.asked.length, 0);
});

test("a citation opens its broadcast at its line until a row is chosen", async (t) => {
  const s = await summaryOf(t);
  assert.equal(s.memory.summary.state().kind, "idle");
  await s.ask();
  assert.equal(s.memory.summary.state().kind, "loading");
  const { channel, query, filter } = s.asked[0];
  assert.deepEqual(
    [channel, query, filter],
    ["studio", "tea", { period: "all", anchor: null, moment: null }],
  );
  await s.finish(0, answer);
  const { bullets, citations } = answer;
  assert.deepEqual(s.memory.summary.state(), {
    kind: "done",
    bullets,
    citations,
    estimated: true,
  });
  assert.deepEqual(s.place(), ["5", 90, "5", 90]);

  s.memory.openCitation(answer.citations[1]);
  await settle();
  assert.equal(s.memory.summary.cited(), 2);
  assert.deepEqual(s.place(), ["8", 640, "8", 640]);
  assert.equal(s.memory.scene().said.text, "quote 2");
  // Opening it again goes back to its start.
  s.memory.player.seek(700);
  await settle();
  s.memory.openCitation(answer.citations[1]);
  await settle();
  assert.equal(s.memory.player.seconds(), 640);

  s.memory.choose(s.memory.rows()[1].key);
  await settle();
  assert.equal(s.memory.summary.cited(), undefined);
  assert.deepEqual(s.place(), ["6", 200, "6", 200]);
  assert.equal(s.memory.summary.state().kind, "done");

  s.memory.openCitation(answer.citations[1]);
  await settle();
  s.memory.summary.close();
  await settle();
  assert.deepEqual([s.memory.summary.state().kind, s.memory.summary.cited()], ["idle", undefined]);
  assert.deepEqual(s.place(), ["6", 200, "6", 200]);
  assert.deepEqual(s.cancelled, []);
});

test("opening a passage that is open already asks to show it again", async (t) => {
  const s = await summaryOf(t);
  await s.ask();
  await s.finish(0, answer);
  // The first passage is the hit that is open without a click.
  const open = s.place();
  const reveals = [s.memory.summary.reveal()];
  for (const cite of [0, 0, 1, 1]) {
    s.memory.openCitation(answer.citations[cite]);
    await settle();
    reveals.push(s.memory.summary.reveal());
    if (cite === 0) assert.deepEqual(s.place(), open);
  }
  assert.equal(new Set(reveals).size, 5);
  s.memory.choose(s.memory.rows()[1].key);
  await settle();
  assert.equal(s.memory.summary.reveal(), reveals.at(-1));
});

test("a summary waits for the hits of the search that is typed now", async (t) => {
  let land;
  const s = await summaryOf(t, {
    search: (query) => query === "cake" && new Promise((resolve) => (land = resolve)),
  });
  assert.equal(s.memory.summary.canAsk(), true);
  s.memory.search("cake");
  await settle();
  // The hits of the last search still show, so the button stays but does nothing.
  assert.equal(s.memory.rows().length, 2);
  assert.deepEqual([s.memory.summary.offered(), s.memory.summary.canAsk()], [true, false]);
  await s.ask();
  assert.deepEqual([s.asked.length, s.memory.summary.state().kind], [0, "idle"]);
  land();
  await settle();
  assert.equal(s.memory.summary.canAsk(), true);
  await s.ask();
  assert.equal(s.asked[0].query, "cake");
});

test("each way a summary ends shows what the person can do", async (t) => {
  const s = await summaryOf(t);
  const end = async (outcome) => {
    await s.ask();
    await s.finish(s.asked.length - 1, outcome);
    return s.memory.summary.state();
  };
  const nothing = { bullets: [], citations: [], estimated: false };
  assert.deepEqual(await end({ status: "done", ...nothing }), { kind: "done", ...nothing });
  assert.deepEqual(await end({ status: "cancelled" }), { kind: "idle" });
  const full = await end({ status: "lowVram" });
  assert.deepEqual([full.kind, full.retryable], ["problem", true]);
  assert.match(full.message, /비디오 메모리가 부족해요/);
  assert.deepEqual(await end({ status: "apiError", problem: "key" }), {
    kind: "problem",
    message: "API 키를 확인하세요",
    retryable: true,
  });
  assert.equal(s.memory.summary.canAsk(), true);

  s.lose();
  const gone = await end({ status: "unavailable" });
  assert.deepEqual([gone.kind, gone.retryable], ["problem", false]);
  await settle();
  // The overview was read again, so nothing offers what no model can do.
  assert.equal(s.memory.overview.value().canSummarize, false);
  assert.deepEqual([s.memory.summary.offered(), s.memory.summary.canAsk()], [false, false]);
  assert.equal(s.memory.summary.state().kind, "problem");
});

test("another search cancels the summary and never shows what the earlier one said", async (t) => {
  const [channel, setChannel] = createSignal("studio");
  const s = await summaryOf(t, { channel });
  const changes = [
    () => s.memory.setPeriod({ last_days: 7 }),
    () => s.memory.search("cake"),
    () => setChannel("other"),
    () => s.memory.search(""),
  ];
  for (const [at, change] of changes.entries()) {
    await s.ask();
    assert.equal(s.memory.summary.state().kind, "loading");
    change();
    await settle();
    assert.equal(s.memory.summary.state().kind, "idle");
    assert.equal(s.cancelled.length, at + 1);
    await (at % 2 ? s.fail(at, new Error("late")) : s.finish(at, answer));
    assert.equal(s.memory.summary.state().kind, "idle");
  }
  assert.deepEqual(s.cancelled, ["studio", "studio", "studio", "other"]);
});

test("an answer goes with its search and does not come back with it", async (t) => {
  const s = await summaryOf(t);
  await s.ask();
  await s.finish(0, answer);
  s.memory.openCitation(answer.citations[1]);
  await settle();
  s.memory.setPeriod({ last_days: 7 });
  await settle();
  assert.deepEqual([s.memory.summary.state().kind, s.memory.summary.cited()], ["idle", undefined]);
  s.memory.setPeriod("all");
  await settle();
  assert.equal(s.memory.summary.state().kind, "idle");
  assert.deepEqual(s.cancelled, []);
});

test("a cancelled summary is no error, and a failed one can be asked for again", async (t) => {
  const s = await summaryOf(t);
  await s.ask();
  s.memory.summary.cancel();
  await settle();
  assert.deepEqual([s.memory.summary.state().kind, s.cancelled], ["idle", ["studio"]]);
  await s.ask();
  // The one before ends only now.
  await s.finish(0, { status: "cancelled" });
  assert.equal(s.memory.summary.state().kind, "loading");
  const error = "the summary model failed: Backend";
  await s.fail(1, error);
  assert.deepEqual(s.memory.summary.state(), { kind: "error", error });
  await s.ask();
  await s.finish(2, answer);
  assert.equal(s.memory.summary.state().kind, "done");
});

test("leaving the tab cancels the summary", async (t) => {
  const cancelled = [];
  const { memory, dispose } = createRoot((dispose) => ({
    dispose,
    memory: createMemory({
      channel: () => "studio",
      source: () => ({
        overview: async () => ({
          terms: [],
          canSummarize: true,
          embeddingModel: { state: "ready" },
          indexing: { running: false },
          fetching: { running: false },
        }),
        streams: async () => [],
        search: async () => ({
          hits: [{ ...broadcast, chunkIdx: 0, lineIdx: 0, line: line(90, "hi") }],
          streams: [],
        }),
        summarizeSearch: () => new Promise(() => {}),
        cancelRag: async (channel) => void cancelled.push(channel),
      }),
    }),
  }));
  memory.search("tea");
  t.after(() => {
    memory.search("");
    flush();
  });
  await settle();
  void memory.summary.ask();
  await settle();
  dispose();
  await settle();
  assert.deepEqual(cancelled, ["studio"]);
});
