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

// Watch moves the route itself when the playlist switches occurrences.
globalThis.location = {
  hash: "",
  replace(hash) {
    this.hash = hash;
  },
};

const { flush } = await import("solid-js");
const playlist = await import("./playlist.ts");
const { setAutoplay } = await import("./autoplay.ts");
const entries = await import("./entries.ts");
const listen = await import("../../listen/queue.ts");

const {
  afterRange,
  arranged,
  begin,
  continueAt,
  cycled,
  eligible,
  ended,
  filtered,
  neighbor,
  pick,
  playingEntry,
  shuffled,
  skipped,
  stuck,
} = playlist;

/** An entry that plays `item`, saved unless `online`. */
function entry(item, online = false) {
  return { play: { item, online }, item, title: `Title ${item}`, channel: "Lumen" };
}

const gone = { play: null, item: null, title: "Unavailable", channel: null };

/** A Watch route playing `item`. */
function watch(item, online = false) {
  return { item, online };
}

function context(list, kind = "playlist") {
  return { kind, name: "Night songs", entries: list };
}

/** Items in play order, from `at`. */
function playing(state) {
  return playingEntry(state)?.play.item;
}

function libraryItem(id, media, provider = "youtube") {
  return {
    id,
    title: `Title ${id}`,
    channel: "c1",
    channelName: "Lumen",
    source: provider ? { provider, id: `v-${id}` } : null,
    published: null,
    durationSeconds: 600,
    media,
    hasThumbnail: false,
  };
}

test("two consecutive occurrences of one video play one after the other", () => {
  const state = begin(context([entry("a"), entry("a"), entry("b")]), 0, 1);
  const second = ended(state, 1);
  assert.equal(second.at, 1);
  assert.equal(playing(second), "a");
  // Another occurrence is another play, even of the same item.
  assert.notEqual(second.turn, state.turn);
  assert.equal(second.restart, false);
  const third = ended(second, second.turn);
  assert.equal(playing(third), "b");
});

test("a click switches by occurrence, and the playing one stays put", () => {
  const state = begin(context([entry("a"), entry("a"), entry("b")]), 0, 1);
  assert.equal(pick(state, 0), state);
  const second = pick(state, 1);
  assert.equal(second.at, 1);
  assert.equal(second.turn, 2);
  assert.equal(pick(second, 1), second);
});

test("an occurrence that cannot play is skipped and cannot be picked", () => {
  const state = begin(context([entry("a"), gone, entry("b")]), 0, 1);
  assert.equal(begin(state, 1, 1), undefined);
  assert.equal(pick(state, 1), state);
  assert.equal(playing(ended(state, 1)), "b");
});

test("the previous and next videos pass what cannot play, and wrap only while the list repeats", () => {
  const state = begin(context([entry("a"), gone, entry("b"), entry("c")]), 0, 1);
  assert.equal(neighbor(state, -1), undefined);
  assert.equal(neighbor(state, 1), 2);
  const last = pick(state, 3);
  assert.equal(neighbor(last, -1), 2);
  assert.equal(neighbor(last, 1), undefined);
  assert.equal(neighbor(cycled(last), 1), 0);
  assert.equal(neighbor(cycled(state), -1), 3);
  // Repeating one video holds only its own end, not the person's step.
  assert.equal(neighbor(cycled(cycled(state)), 1), 2);
  assert.equal(neighbor(cycled(begin(context([entry("a")]), 0, 1)), 1), undefined);
});

test("only a play the person chose counts as picked", () => {
  const state = begin(context([entry("a"), entry("b"), entry("c")]), 0, 1);
  assert.equal(state.picked, true);
  const next = ended(state, 1);
  assert.equal(next.picked, false);
  assert.equal(pick(next, 2).picked, true);
  assert.equal(skipped(pick(next, 0), 3, "failed").picked, false);
});

test("a failed start skips the occurrence for the rest of the context, even on repeat", () => {
  let state = cycled(begin(context([entry("a", true), entry("b")]), 0, 1));
  assert.equal(state.repeat, "list");
  state = skipped(state, 1, "failed");
  assert.equal(playing(state), "b");
  assert.deepEqual(state.failed, [0]);
  assert.equal(pick(state, 0), state);
  // Around the list, past the failed one, to the only one left.
  state = ended(state, state.turn);
  assert.equal(playing(state), "b");
  assert.equal(state.restart, true);
  state = skipped(state, state.turn, "failed");
  assert.equal(stuck(state), "failed");
  assert.equal(ended(state, state.turn), state);
  // Another error from the stuck play marks nothing twice.
  assert.deepEqual(skipped(state, state.turn, "failed").failed, [0, 1]);
});

test("nothing eligible stops on repeat instead of going around", () => {
  let state = begin(context([entry("a"), entry("b"), entry("c")]), 0, 1);
  state = cycled(filtered(state, "songs"));
  for (let step = 0; step < 3; step++) state = skipped(state, state.turn, "empty");
  assert.equal(stuck(state), "empty");
  const turn = state.turn;
  assert.equal(skipped(state, turn, "empty").turn, turn);
  // A new filter checks every entry again.
  assert.deepEqual(filtered(state, "talk").empty, []);
  assert.equal(stuck(filtered(state, "talk")), undefined);
});

test("an occurrence without eligible ranges can still be picked after an edit", () => {
  let state = filtered(begin(context([entry("a"), entry("b")]), 0, 1), "songs");
  state = skipped(state, 1, "empty");
  assert.equal(playing(state), "b");
  const back = pick(state, 0);
  assert.equal(playing(back), "a");
  assert.deepEqual(back.empty, []);
});

test("repeat cycles off, list, one, and stops after the last with repeat off", () => {
  let state = begin(context([entry("a"), entry("b")]), 1, 1);
  assert.equal(ended(state, 1), state);
  state = cycled(state);
  const around = ended(state, 1);
  assert.equal(playing(around), "a");
  state = cycled(state);
  assert.equal(state.repeat, "one");
  const again = ended(state, 1);
  assert.equal(again.at, 1);
  assert.equal(again.turn, 2);
  assert.equal(again.restart, true);
  assert.equal(cycled(state).repeat, "off");
});

test("shuffle keeps the current item first and restores the original order", () => {
  const list = context(["a", "b", "c", "d", "e"].map((item) => entry(item)));
  const state = begin(list, 2, 1);
  let calls = 0;
  const mixed = shuffled(state, () => [0.1, 0.9, 0.4, 0.2][calls++ % 4]);
  assert.equal(mixed.at, 0);
  assert.equal(mixed.order[0], 2);
  assert.deepEqual(
    [...mixed.order].sort((a, b) => a - b),
    [0, 1, 2, 3, 4],
  );
  assert.equal(mixed.turn, state.turn);
  const moved = ended(mixed, mixed.turn);
  const restored = shuffled(moved);
  assert.deepEqual(restored.order, [0, 1, 2, 3, 4]);
  assert.equal(restored.order[restored.at], moved.order[moved.at]);
  assert.equal(restored.shuffled, false);
});

test("a late end, failure, or load or edit that finds no range from one play cannot change the next", () => {
  const state = begin(context([entry("a"), entry("b"), entry("c")]), 0, 1);
  const next = ended(state, 1);
  assert.equal(ended(next, 1), next);
  assert.equal(skipped(next, 1, "failed"), next);
  assert.equal(skipped(next, 1, "empty"), next);
});

test("songs play the tracks joined, talk what analysis heard outside them", () => {
  const songs = [
    { start: 100, end: 200 },
    { start: 190, end: 250 },
    { start: 400, end: 500 },
  ];
  const analyzed = [
    { start: 0, end: 300 },
    { start: 350, end: 600 },
  ];
  assert.equal(eligible("all", songs, analyzed, []), undefined);
  assert.deepEqual(eligible("songs", songs, analyzed, []), [
    { start: 100, end: 250 },
    { start: 400, end: 500 },
  ]);
  // Unknown stretches between analyses are never talk, nor slivers between songs.
  assert.deepEqual(eligible("talk", [...songs, { start: 500.5, end: 520 }], analyzed, []), [
    { start: 0, end: 100 },
    { start: 250, end: 300 },
    { start: 350, end: 400 },
    { start: 520, end: 600 },
  ]);
  // Singing no song names is not talk either.
  assert.deepEqual(eligible("talk", songs, analyzed, [{ start: 20, end: 60 }]), [
    { start: 0, end: 20 },
    { start: 60, end: 100 },
    { start: 250, end: 300 },
    { start: 350, end: 400 },
    { start: 500, end: 600 },
  ]);
  assert.deepEqual(eligible("talk", songs, [], []), []);
  assert.deepEqual(eligible("songs", [], analyzed, []), []);
});

test("a filter change continues inside a range or moves to the next", () => {
  const ranges = [
    { start: 100, end: 250 },
    { start: 400, end: 500 },
  ];
  assert.equal(continueAt(ranges, 0), 100);
  assert.equal(continueAt(ranges, 120), 120);
  assert.equal(continueAt(ranges, 300), 400);
  assert.equal(continueAt(ranges, 499.99), undefined);
  assert.equal(continueAt(ranges, 600), undefined);
});

test("playback that runs out of a range goes to the next, however far it moved", () => {
  const ranges = [
    { start: 100, end: 250 },
    { start: 400, end: 500 },
  ];
  assert.equal(afterRange(ranges, 249.7, 250.1, false), 400);
  assert.equal(afterRange(ranges, 499.8, 500, false), "end");
  assert.equal(afterRange(ranges, 200, 200.25, false), undefined);
  assert.equal(afterRange(ranges, 300, 300.25, false), undefined);
  // Across a gap in a broadcast, or a slow report at high speed.
  assert.equal(afterRange(ranges, 249.8, 320, false), 400);
  // Just after a seek, only a short move counts, since a long one may be a stale report.
  assert.equal(afterRange(ranges, 249.7, 250.1, true), 400);
  assert.equal(afterRange(ranges, 200, 320, true), undefined);
});

test("lists keep current entries, repeats and what can play", () => {
  const saved = libraryItem("a", "saved");
  const online = libraryItem("b", "metadataOnly");
  const missing = libraryItem("c", "fileMissing");
  const local = libraryItem("d", "metadataOnly", null);
  const detail = {
    playlist: { name: "Night songs" },
    entries: [
      { video: "v-a", title: null, availability: "available", item: saved },
      { video: "v-a", title: null, availability: "available", item: saved },
      { video: "v-b", title: "Listed", availability: "available", item: online },
      { video: "v-x", title: null, availability: "unavailable", item: online },
      { video: "v-y", title: null, availability: "available", item: null },
      // Saved before the publisher made it unavailable.
      { video: "v-a", title: null, availability: "unavailable", item: saved },
    ],
    removed: [{ video: "v-r", occurrence: 1, item: saved }],
  };
  const found = entries.playlistContext(detail, () => undefined);
  assert.equal(found.entries.length, 6);
  assert.deepEqual(
    found.entries.map((one) => one.play),
    [
      { item: "a", online: false },
      { item: "a", online: false },
      { item: "b", online: true },
      null,
      null,
      { item: "a", online: false },
    ],
  );
  assert.equal(found.entries[2].title, "Listed");
  assert.equal(found.entries[4].title, "v-y");
  const search = entries.searchContext("", [saved, online, missing, local], () => "thumb");
  assert.equal(search.name, "검색");
  assert.deepEqual(
    search.entries.map((one) => one.play?.online ?? null),
    [false, true, null, null],
  );
  const collection = entries.collectionContext(
    { name: "Mine", items: ["a", "gone", "b"] },
    new Map([
      ["a", saved],
      ["b", online],
    ]),
    () => undefined,
  );
  assert.deepEqual(
    collection.entries.map((one) => one.play?.item ?? null),
    ["a", null, "b"],
  );
});

test("a channel's airing or recording stream does not play online", () => {
  const item = {
    id: "a",
    title: "Stream",
    source: { provider: "youtube", id: "v" },
    hasMedia: false,
    missingMedia: false,
    airing: null,
  };
  const found = entries.channelContext(
    "Lumen",
    [item, { ...item, id: "b", airing: "live" }, { ...item, id: "c" }],
    (id) => id === "c",
    () => undefined,
  );
  assert.deepEqual(
    found.entries.map((one) => one.play),
    [{ item: "a", online: true }, null, null],
  );
});

test("Watch keeps the context only from a list's click until it leaves", () => {
  const list = () => context([entry("a"), entry("a"), entry("b")]);
  // A direct open plays alone.
  playlist.arrive(watch("a"));
  flush();
  assert.equal(playlist.playlist().kind, "video");
  assert.equal(playlist.listed(playlist.playlist()), false);
  location.hash = "#collection/night";
  playlist.follow(list, 1);
  playlist.arrive(watch("a"));
  flush();
  const opened = playlist.playlist();
  assert.equal(opened?.at, 1);
  assert.equal(opened.href, "#collection/night");
  // The route arriving at the playing item keeps it.
  playlist.arrive(watch("a"));
  flush();
  assert.equal(playlist.playlist(), opened);
  // The occurrence ends, and the route follows the next.
  playlist.finish(opened.turn);
  flush();
  assert.equal(location.hash, "#play/b");
  assert.equal(playing(playlist.playlist()), "b");
  // An end that arrives late from the occurrence before changes nothing.
  const now = playlist.playlist();
  playlist.finish(opened.turn);
  playlist.skip(opened.turn, "failed");
  flush();
  assert.equal(playlist.playlist(), now);
  // The same item opened online in place of its saved media drops it.
  playlist.arrive(watch("b", true));
  flush();
  assert.equal(playlist.playlist().kind, "video");
  playlist.follow(list, 2);
  playlist.arrive(watch("b"));
  flush();
  // Another item opened directly drops it.
  playlist.arrive(watch("c"));
  flush();
  assert.equal(playlist.playlist().kind, "video");
  // So does leaving Watch, and a click that never reached Watch is forgotten.
  playlist.follow(list, 0);
  playlist.arrive(watch("a"));
  playlist.arrive(undefined);
  flush();
  assert.equal(playlist.playlist(), undefined);
  playlist.follow(list, 2);
  playlist.arrive(undefined);
  playlist.arrive(watch("b"));
  flush();
  assert.equal(playlist.playlist().kind, "video");
});

test("a new context never repeats a turn of one before", () => {
  const list = () => context([entry("a"), entry("b")]);
  playlist.follow(list, 0);
  playlist.arrive(watch("a"));
  flush();
  const first = playlist.playlist().turn;
  playlist.arrive(undefined);
  playlist.follow(list, 0);
  playlist.arrive(watch("a"));
  flush();
  assert.ok(playlist.playlist().turn > first);
  playlist.arrive(undefined);
  flush();
});

test("song mode keeps its own queue while Watch plays a list", () => {
  listen.startQueue([
    {
      item: "a",
      online: false,
      key: "line:s:1",
      title: "Song",
      artist: null,
      songs: [],
      stream: "Stream",
      channel: null,
    },
  ]);
  flush();
  const queued = listen.queue();
  playlist.follow(() => context([entry("a"), entry("b")]), 0);
  playlist.arrive(watch("a"));
  playlist.setFilter("songs");
  playlist.cycleRepeat();
  playlist.toggleShuffle();
  playlist.arrive(undefined);
  flush();
  assert.equal(listen.queue(), queued);
  assert.equal(queued.repeat, "off");
  assert.equal(queued.shuffled, false);
});

test("a list plays from its first entry that can, or shuffled from any", () => {
  const list = context([gone, entry("a"), entry("b", true)]);
  playlist.playList(list, false);
  assert.equal(location.hash, "#play/a");
  playlist.arrive(watch("a"));
  flush();
  assert.deepEqual(playlist.playlist().order, [0, 1, 2]);
  assert.equal(playlist.playlist().at, 1);
  playlist.arrive(undefined);

  playlist.playList(list, true);
  playlist.arrive(location.hash === "#play/a" ? watch("a") : watch("b", true));
  flush();
  const shown = playlist.playlist();
  assert.equal(shown.shuffled, true);
  assert.equal(shown.at, 0);
  assert.equal(playlist.playHref(playingEntry(shown).play), location.hash);
  playlist.arrive(undefined);
  flush();

  location.hash = "#playlists";
  playlist.playList(context([gone]), true);
  assert.equal(location.hash, "#playlists");
});

test("without autoplay a channel's list stays put, and goes on once it is back", () => {
  const open = (kind) => {
    playlist.arrive(undefined);
    playlist.follow(() => context([entry("a"), entry("b")], kind), 0);
    playlist.arrive(watch("a"));
    flush();
    return playlist.playlist().turn;
  };
  setAutoplay(false);
  flush();
  const turn = open("channel");
  playlist.finish(turn);
  assert.equal(playlist.skip(turn, "empty"), false);
  flush();
  assert.equal(playing(playlist.playlist()), "a");
  assert.equal(stuck(playlist.playlist()), "empty");
  playlist.recheck(turn);
  flush();
  assert.equal(stuck(playlist.playlist()), undefined);
  // A playlist goes on either way.
  playlist.finish(open("playlist"));
  flush();
  assert.equal(playing(playlist.playlist()), "b");
  const again = open("channel");
  setAutoplay(true);
  flush();
  playlist.finish(again);
  flush();
  assert.equal(playing(playlist.playlist()), "b");
  playlist.arrive(undefined);
  flush();
});

test("a filter with nothing to play never leaves a video the person named", () => {
  const open = () => {
    playlist.arrive(undefined);
    playlist.follow(() => context([entry("a"), entry("b"), entry("c")]), 0);
    playlist.arrive(watch("a"));
    flush();
    return playlist.playlist().turn;
  };
  // The video the list opened on stays, marked as having nothing.
  let turn = open();
  playlist.setFilter("songs");
  flush();
  assert.equal(playlist.skip(turn, "empty"), false);
  flush();
  assert.equal(playing(playlist.playlist()), "a");
  assert.equal(stuck(playlist.playlist()), "empty");
  // So does a row the person picks.
  playlist.switchTo(2);
  flush();
  turn = playlist.playlist().turn;
  assert.equal(playlist.skip(turn, "empty"), false);
  flush();
  assert.equal(playing(playlist.playlist()), "c");
  // A step to the video before or after goes on to one that plays.
  open();
  playlist.stepTo(1);
  flush();
  turn = playlist.playlist().turn;
  assert.equal(playing(playlist.playlist()), "b");
  assert.equal(playlist.skip(turn, "empty"), true);
  flush();
  assert.equal(playing(playlist.playlist()), "c");
  // Playback that reaches such a video moves on, unless it already plays there.
  turn = open();
  playlist.finish(turn);
  flush();
  turn = playlist.playlist().turn;
  assert.equal(playing(playlist.playlist()), "b");
  assert.equal(playlist.skip(turn, "empty", true), false);
  flush();
  assert.equal(playing(playlist.playlist()), "b");
  playlist.recheck(turn);
  flush();
  assert.equal(playlist.skip(turn, "empty"), true);
  flush();
  assert.equal(playing(playlist.playlist()), "c");
  playlist.arrive(undefined);
  flush();
});

/** The items of `state` in play order. */
const inOrder = (state) => state.order.map((index) => state.entries[index].item);

function own(manual, at = 1) {
  const list = context([entry("a"), entry("b"), entry("c"), entry("d")]);
  return begin({ ...list, own: { id: "night", manual } }, at, 1);
}

test("the person's own list keeps the playing item as they reorder it and take items out", () => {
  const state = own(true);
  const moved = arranged(state, ["d", "a", "b", "c"]);
  assert.deepEqual(inOrder(moved), ["d", "a", "b", "c"]);
  assert.equal(playing(moved), "b");
  assert.equal(moved.turn, state.turn);
  const fewer = arranged(moved, ["d", "b", "c"]);
  assert.deepEqual(inOrder(fewer), ["d", "b", "c"]);
  // An undo puts it back, and an item the list did not hold waits.
  assert.deepEqual(inOrder(arranged(fewer, ["d", "a", "b", "c", "new"])), ["d", "a", "b", "c"]);
  // The playing one stays where it was once it is out.
  const without = arranged(moved, ["d", "a", "c"]);
  assert.deepEqual(inOrder(without), ["d", "a", "b", "c"]);
  assert.equal(playing(without), "b");
  // It keeps its neighbours as others leave and come back.
  const least = arranged(without, ["a", "c"]);
  assert.deepEqual(inOrder(least), ["a", "b", "c"]);
  assert.deepEqual(inOrder(arranged(least, ["d", "a", "c"])), ["d", "a", "b", "c"]);
  assert.equal(arranged(state, ["a", "b", "c", "d"]), state);
});

test("a list opened by date follows only what leaves it", () => {
  const state = own(false);
  assert.equal(arranged(state, ["d", "c", "b", "a"]), state);
  assert.deepEqual(inOrder(arranged(state, ["d", "b", "a"])), ["a", "b", "d"]);
});

test("a shuffled list keeps its order as the person's changes, and ends in the new one", () => {
  const mixed = shuffled(own(true), () => 0);
  const before = inOrder(mixed);
  const moved = arranged(mixed, ["d", "c", "b", "a"]);
  assert.deepEqual(inOrder(moved), before);
  assert.deepEqual(inOrder(shuffled(moved)), ["d", "c", "b", "a"]);
  assert.equal(playing(shuffled(moved)), "b");
});
