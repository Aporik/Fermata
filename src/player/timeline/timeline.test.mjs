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
const { filtered, playingEntry, sameEntries, timeline } = await import("./timeline.ts");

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

const keys = (entries) => entries.map((entry) => entry.key);

/** A singing stream: talk, a song sung twice, talk between, talk after. */
function stream() {
  const songs = [song(1, "Silver Rain", 120), song(2, "Silver Rain", 400)];
  const tracks = [track(1, 120, 300), track(2, 400, 580)];
  const analyzed = [
    { start: 0, end: 640 },
    { start: 660, end: 700 },
  ];
  return { songs, tracks, analyzed };
}

test("songs and talk interleave by time, and a repeated song keeps one line per occurrence", () => {
  assert.deepEqual(keys(timeline(stream())), [
    "quiet:0",
    "song:line:s:1",
    "quiet:300000",
    "song:line:s:2",
    "quiet:580000",
    "quiet:660000",
  ]);
});

test("following highlights the occurrence that plays and clears in an unknown gap", () => {
  const { tracks } = stream();
  const entries = timeline(stream());
  assert.equal(playingEntry(entries, tracks, 5), "quiet:0");
  assert.equal(playingEntry(entries, tracks, 130), "song:line:s:1");
  assert.equal(playingEntry(entries, tracks, 450), "song:line:s:2");
  assert.equal(playingEntry(entries, tracks, 670), "quiet:660000");
  assert.equal(playingEntry(entries, tracks, 650), undefined);
});

test("filtering only changes what shows and keeps both occurrences of a song", () => {
  const entries = timeline(stream());
  assert.deepEqual(keys(filtered(entries, "songs")), ["song:line:s:1", "song:line:s:2"]);
  const talk = filtered(entries, "talk");
  assert.equal(talk.length, 4);
  assert.ok(talk.every((entry) => entry.kind === "quiet"));
  assert.equal(filtered(entries, "all"), entries);
});

test("an entry seeks to where the bar holds it, and an unplaced song cannot seek", () => {
  const songs = [song(1, "Silver Rain", 120), song(3, "Paper Moon", null)];
  const entries = timeline({ songs, tracks: [], analyzed: [] });
  assert.deepEqual(
    entries.map((entry) => entry.at),
    [120, undefined],
  );
  // A track places a row the list leaves unplaced.
  const tracked = timeline({
    songs: [song(3, "Paper Moon", null)],
    tracks: [track(3, 200, 380)],
    analyzed: [],
  });
  assert.equal(tracked[0].at, 200);
});

test("analysed sound shows outside songs, and unknown coverage never does", () => {
  const entries = timeline({
    songs: [song(1, "Silver Rain", 120)],
    tracks: [track(1, 120, 300), track(null, 500, 520)],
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
});

test("an edit keeps entries by key, and by time and title when it copies the list", () => {
  const list = (songs) => timeline({ ...stream(), songs, tracks: [] });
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
