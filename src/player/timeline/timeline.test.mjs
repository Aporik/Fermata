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
const { entryOf, filtered, find, hitRows, playingEntry, sameEntries, timeline } =
  await import("./timeline.ts");
const { fold } = await import("../../organize/fold.ts");
const { marks, matches, queryWords } = await import("../transcripts/find.ts");

/** A setlist line placed at `at`, or unplaced with `null`. */
function song(line, title, at, extra = {}) {
  return {
    key: { kind: "line", snapshot: "s", line },
    start: { seconds: at ?? 600, at },
    original: null,
    songs: [{ title, artist: "Lumen" }],
    nonSong: false,
    links: [],
    removed: false,
    raw: "",
    first: false,
    ...extra,
  };
}

function track(line, start, end) {
  return {
    row: line === null ? null : { kind: "line", snapshot: "s", line },
    title: line === null ? "노래 1" : "Silver Rain",
    start,
    end,
    estimated: false,
    audio: line === null ? { version: "v", start } : null,
  };
}

function row(key, start, end, text, kind = "generated") {
  const placed = start !== null;
  return {
    key,
    kind,
    start: { seconds: start ?? 5, at: placed ? start : null },
    end: { seconds: end ?? 6, at: placed ? end : null },
    text,
    target: null,
    edit: null,
  };
}

function segment(id, start, end, heading = null, sentences = []) {
  return { id, start, end, heading, sentences };
}

const sentence = (text, rows) => ({
  text,
  rows: rows.map(([start, line]) => ({ start, text: line })),
  seek: rows.length ? { version: null, start: rows[0][0] } : null,
});

const kinds = (entries) => entries.map((entry) => `${entry.kind}:${entry.key}`);

/** A singing stream: talk, a song sung twice, talk between, talk after. */
function stream() {
  const songs = [song(1, "Silver Rain", 120), song(2, "Silver Rain", 400)];
  const tracks = [track(1, 120, 300), track(2, 400, 580)];
  const rows = [
    row("a", 0, 10, "こんばんは"),
    row("b", 10, 20, "ケーキの話"),
    row("s", 120, 300, "", "skipped"),
    row("c", 310, 320, "もう一回歌います"),
    row("d", 600, 610, "ありがとう"),
    row("e", 610, 680, "長い一人語り"),
  ];
  const talk = [
    segment(1, 0, 20, "인사", [sentence("인사했다.", [[0, "こんばんは"]])]),
    segment(2, 310, 320, "다시 노래", [sentence("한 번 더 부른다고 했다.", [[310, "もう一回"]])]),
    segment(3, 600, 610, "감사", [sentence("고맙다고 했다.", [[600, "ありがとう"]])]),
  ];
  return { songs, tracks, rows, talk, analyzed: [{ start: 0, end: 700 }] };
}

test("songs and talk interleave by time, and a repeated song keeps one line per occurrence", () => {
  const entries = timeline(stream());
  assert.deepEqual(kinds(entries), [
    "talk:talk:1",
    "song:song:line:s:1",
    "talk:talk:2",
    "song:song:line:s:2",
    "talk:talk:3",
    // The 70-second row stays readable outside the saved segments.
    "range:range:610000",
  ]);
  // Skipped singing under a song is the song itself.
  assert.equal(entryOf(entries, "s"), undefined);
  assert.deepEqual(
    entries.find((entry) => entry.key === "talk:1").rows.map((found) => found.key),
    ["a", "b"],
  );
});

test("following highlights the occurrence that plays and clears in an unknown gap", () => {
  const { songs, tracks, rows, talk, analyzed } = stream();
  const entries = timeline({ songs, tracks, rows, talk, analyzed });
  assert.equal(playingEntry(entries, tracks, 5), "talk:1");
  assert.equal(playingEntry(entries, tracks, 130), "song:line:s:1");
  assert.equal(playingEntry(entries, tracks, 450), "song:line:s:2");
  assert.equal(playingEntry(entries, tracks, 650), "range:610000");
  assert.equal(playingEntry(entries, tracks, 50), undefined);
});

test("filtering only changes what shows and keeps both occurrences of a song", () => {
  const entries = timeline(stream());
  const position = 130;
  const songs = filtered(entries, "songs");
  assert.deepEqual(
    songs.map((entry) => entry.key),
    ["song:line:s:1", "song:line:s:2"],
  );
  const talk = filtered(entries, "talk");
  assert.ok(talk.every((entry) => entry.kind !== "song"));
  assert.equal(filtered(entries, "all"), entries);
  // What plays is worked out from every entry, so a filter never moves or skips playback.
  assert.equal(playingEntry(entries, stream().tracks, position), "song:line:s:1");
  assert.ok(!talk.some((entry) => entry.key === playingEntry(entries, stream().tracks, position)));
});

test("an entry seeks to where the bar holds it, and an unplaced song cannot seek", () => {
  const songs = [song(1, "Silver Rain", 120), song(3, "Paper Moon", null)];
  const entries = timeline({ songs, tracks: [], rows: [], talk: [], analyzed: [] });
  assert.deepEqual(
    entries.map((entry) => entry.at),
    [120, undefined],
  );
  // A track places a row the list leaves unplaced.
  const tracked = timeline({
    songs: [song(3, "Paper Moon", null)],
    tracks: [track(3, 200, 380)],
    rows: [],
    talk: [],
    analyzed: [],
  });
  assert.equal(tracked[0].at, 200);
});

test("a later song edit over a saved paragraph keeps the paragraph and highlights the song", () => {
  const { rows, talk } = stream();
  // The second performance now starts at 305, over segment 2's recorded 310-320.
  const songs = [song(1, "Silver Rain", 120), song(2, "Silver Rain", 305)];
  const tracks = [track(1, 120, 300), track(2, 305, 580)];
  const entries = timeline({ songs, tracks, rows, talk, analyzed: [] });
  const moved = entries.find((entry) => entry.key === "talk:2");
  assert.equal(moved.start, 310);
  assert.equal(playingEntry(entries, tracks, 315), "song:line:s:2");
});

test("a rerun or a stale edit's reload keeps a typed row in the same open entry", () => {
  const before = timeline(stream());
  const { rows, ...rest } = stream();
  // The rerun rewrites every text and finds one more row inside the first segment.
  const rerun = [
    ...rows.map((found) => ({ ...found, text: `${found.text}!` })),
    row("f", 12, 14, "追加"),
  ];
  rerun.sort((a, b) => (a.start.at ?? 0) - (b.start.at ?? 0));
  const after = timeline({ ...rest, rows: rerun });
  assert.deepEqual(kinds(after), kinds(before));
  for (const key of ["b", "c", "e"]) assert.equal(entryOf(after, key), entryOf(before, key));
  assert.equal(entryOf(after, "f"), "talk:1");
});

test("editing or hiding a range's first row, or moving a window's bounds, keeps entry keys", () => {
  const input = (first, start) => ({
    songs: [],
    tracks: [],
    rows: [first, row("g1", 10, 20, "二"), row("g2", 400, 405, "三")],
    talk: [segment(1, start, 20)],
    analyzed: [],
  });
  const before = timeline(input(row("g0", 0, 10, "一"), 0));
  // Hiding the first row moves the window past it, and the hidden row gets its own range.
  const hidden = timeline(input(row("h0", 0, 10, "一", "hidden"), 10));
  assert.deepEqual(kinds(before), ["talk:talk:1", "range:range:400000"]);
  assert.deepEqual(kinds(hidden), ["range:range:0", "talk:talk:1", "range:range:400000"]);
  const edited = timeline({ ...input(row("g0", 0, 10, "一"), 0), talk: [] });
  const renamed = timeline({ ...input(row("e9", 0, 10, "いち", "edited"), 0), talk: [] });
  assert.deepEqual(kinds(renamed), kinds(edited));
});

test("a saved bound rounded up past its first row, and overlapping segments, claim each row once", () => {
  const rows = [row("a", 12.3456, 20, "一"), row("b", 300, 320, "二"), row("c", 310, 330, "三")];
  const entries = timeline({
    songs: [],
    tracks: [],
    rows,
    talk: [segment(1, 12.346, 315), segment(2, 310, 330)],
    analyzed: [],
  });
  assert.deepEqual(kinds(entries), ["talk:talk:1", "talk:talk:2"]);
  assert.deepEqual(
    entries.map((entry) => entry.rows.map((found) => found.key)),
    [["a", "b", "c"], []],
  );
});

test("a timeline without a summary shows talk windows and keeps every row reachable", () => {
  const { songs, tracks, rows } = stream();
  const windows = [segment(1, 0, 20), segment(2, 310, 320)];
  const entries = timeline({ songs, tracks, rows, talk: windows, analyzed: [] });
  const reachable = rows.filter((found) => found.kind !== "skipped").map((found) => found.key);
  assert.ok(reachable.every((key) => entryOf(entries, key) !== undefined));
  assert.ok(
    entries.filter((entry) => entry.kind === "talk").every((entry) => !entry.segment.heading),
  );
});

test("a timeline without songs groups rows between talk segments", () => {
  const rows = [row("a", 0, 5, "一"), row("b", 400, 405, "二"), row("c", 410, 415, "三")];
  const entries = timeline({
    songs: [],
    tracks: [],
    rows,
    talk: [segment(1, 0, 5, "처음", [sentence("시작했다.", [[0, "一"]])])],
    analyzed: [],
  });
  assert.deepEqual(kinds(entries), ["talk:talk:1", "range:range:400000"]);
  assert.deepEqual(
    entries[1].rows.map((found) => found.key),
    ["b", "c"],
  );
});

test("a timeline without text shows analysed sound outside songs and never unknown coverage", () => {
  const entries = timeline({
    songs: [song(1, "Silver Rain", 120)],
    tracks: [track(1, 120, 300), track(null, 500, 520)],
    rows: [],
    talk: [],
    analyzed: [
      { start: 0, end: 400 },
      { start: 450, end: 600 },
    ],
  });
  assert.deepEqual(
    entries.map((entry) => [entry.kind, entry.start ?? entry.at, entry.end]),
    [
      ["quiet", 0, 120],
      ["song", 120, undefined],
      ["quiet", 300, 400],
      ["quiet", 450, 500],
      ["song", 500, undefined],
      ["quiet", 520, 600],
    ],
  );
  // Text takes the place of the analysis.
  const spoken = timeline({
    songs: [],
    tracks: [],
    rows: [row("a", 0, 5, "一")],
    talk: [],
    analyzed: [{ start: 0, end: 600 }],
  });
  assert.deepEqual(kinds(spoken), ["range:range:0"]);
});

test("unplaced rows gather at the end, and a hidden row shown while editing stays reachable", () => {
  const rows = [
    row("a", 0, 5, "一"),
    row("h", 300, 305, "隠した", "hidden"),
    row("u", null, null, "別の録画"),
  ];
  const entries = timeline({
    songs: [],
    tracks: [],
    rows,
    // Only the visible row was eligible, so the hidden one lies outside every segment.
    talk: [segment(1, 0, 5)],
    analyzed: [],
  });
  assert.deepEqual(kinds(entries), ["talk:talk:1", "range:range:300000", "untimed:untimed"]);
  assert.equal(entryOf(entries, "h"), "range:300000");
});

test("find steps through headings and paragraphs with every word, then rows", () => {
  const entries = timeline(stream());
  assert.deepEqual(find(entries, queryWords("한 번 더")), [{ entry: "talk:2", row: undefined }]);
  // Words may lie across the heading and the paragraph, but every one must appear.
  assert.deepEqual(find(entries, queryWords("다시 부른다고")), [
    { entry: "talk:2", row: undefined },
  ]);
  assert.deepEqual(find(entries, queryWords("다시 고맙다고")), []);
  // Rows fold as global search does.
  assert.deepEqual(find(entries, queryWords("ケーキ")), [{ entry: "talk:1", row: "b" }]);
  assert.deepEqual(find(entries, queryWords("ケーキ 一人")), []);
  assert.deepEqual(find(entries, queryWords("語り")), [{ entry: "range:610000", row: "e" }]);
});

test("find reads each row as its marks do, on every query and after an edit", () => {
  const texts = [
    "ケーキを食べた、ＡＢＣ!",
    "ｹﾞｰﾑと㍿…か\u3099",
    "ΟΔΟΣ ΟΔΟΣ",
    "\u1100\uFFC2 한국어",
    "👩‍👩‍👧 ♪ Ｌｉｖｅ",
  ];
  const rows = texts.map((text, index) => row(`r${index}`, index, index + 1, text));
  const list = (rows) => timeline({ songs: [], tracks: [], rows, talk: [], analyzed: [] });
  const entries = list(rows);
  const found = (entries, words) => find(entries, words).map((result) => result.row);
  for (const query of [
    "ケーキ",
    "abc",
    "ゲーム",
    "株式会社",
    "が",
    "οδος",
    "οδοσ",
    "각",
    "가",
    "live",
  ]) {
    const words = queryWords(query);
    const expected = rows.filter((row) => matches(row.text, words)).map((row) => row.key);
    assert.deepEqual(found(entries, words), expected, query);
  }
  assert.deepEqual(found(entries, queryWords("ケーキ")), ["r0"]);
  const edited = list([{ ...rows[0], text: "パンを食べた" }, ...rows.slice(1)]);
  assert.deepEqual(found(edited, queryWords("ケーキ")), []);
  assert.deepEqual(found(edited, queryWords("パン")), ["r0"]);
});

test("text folded in one call marks the same places as text folded by character", () => {
  // `♪` folds to itself, and a text that holds it always folds by character.
  // The long blocks of ideographs and Hangul syllables are uniform, so a sample covers them.
  for (let code = 0x20; code < 0x10000; code += code >= 0x4e00 && code < 0xd790 ? 13 : 1) {
    const character = String.fromCharCode(code);
    if (character === "♪") continue;
    const text = `カ${character}한${character}カa${character}カ`;
    const words = ["か", "한", `a${fold(character)}`];
    assert.deepEqual(marks(text, words), marks(`${text}♪`, words), `U+${code.toString(16)}`);
  }
  assert.deepEqual(marks("ＡＢ カタカナ ab", ["ab", "たか"]), [
    { start: 0, end: 2 },
    { start: 4, end: 6 },
    { start: 8, end: 10 },
  ]);
});

test("a split phrase from search reveals both rows, even across segments", () => {
  const rows = [
    row("a", 0, 5, "今日も"),
    row("x", 5, 6, "", "hidden"),
    row("b", 300, 305, "ございます"),
    row("c", 310, 315, "またね"),
  ];
  const keys = hitRows(rows, 0, true);
  assert.deepEqual(keys, ["a", "b"]);
  const entries = timeline({
    songs: [],
    tracks: [],
    rows,
    talk: [segment(1, 0, 5), segment(2, 300, 320)],
    analyzed: [],
  });
  assert.deepEqual(
    keys.map((key) => entryOf(entries, key)),
    ["talk:1", "talk:2"],
  );
  assert.deepEqual(hitRows(rows, 300, false), ["b"]);
  assert.deepEqual(hitRows(rows, 42, true), []);
});

test("the second of two identical sentences keeps its own saved rows", () => {
  const twice = [
    segment(1, 0, 20, "인사", [
      sentence("또 만나요.", [[0, "またね"]]),
      sentence("또 만나요.", [[12, "またね"]]),
    ]),
  ];
  const [entry] = timeline({
    songs: [],
    tracks: [],
    rows: [row("a", 0, 1, "またね"), row("b", 12, 13, "またね")],
    talk: twice,
    analyzed: [],
  });
  const [first, second] = entry.segment.sentences;
  assert.equal(first.text, second.text);
  assert.equal(second.rows[0].start, 12);
  assert.equal(second.seek.start, 12);
});

test("an edit keeps entries by key, and by time and title when it copies the list", () => {
  const list = (songs) => timeline({ ...stream(), songs, tracks: [], talk: [], rows: [] });
  const own = (id, title, at) => song(0, title, at, { key: { kind: "authored", id } });
  const before = list([song(1, "Silver Rain", 120), song(2, "Silver Rain", 400)]);
  const songs = (entries) => entries.filter((entry) => entry.kind === "song");
  const moved = list([song(1, "Silver Rain", 500), song(2, "Silver Rain", 400)]);
  assert.deepEqual(sameEntries(songs(before), songs(moved)), [1, 0]);
  const copied = list([
    own("a", "Silver Rain", 120),
    own("b", "Morning Glass", 300),
    own("c", "Silver Rain", 400),
    own("d", "Silver Rain", 400),
  ]);
  assert.deepEqual(sameEntries(songs(before), songs(copied)), [0, undefined, 1, undefined]);
});
