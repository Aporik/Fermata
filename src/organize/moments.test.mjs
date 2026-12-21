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

const { clipHref, firstTime, noteHref, screenshotHref, TIME } = await import("./moments.ts");
const { routeFromHash } = await import("../channels/route.ts");

const ITEM = "00000000-0000-4000-8000-000000000001";
const VERSION = "00000000-0000-4000-8000-000000000002";

/** What the address opens, without what it leaves unset. */
function opened(href) {
  const { kind, item, start, version, online, notes, overview, transcript } = routeFromHash(href);
  assert.equal(kind, "play");
  assert.equal(overview, false);
  assert.equal(transcript, undefined);
  return { item, start, version, online, notes };
}
const onItem = { item: ITEM, start: undefined, version: undefined, online: false, notes: false };

function item(media, provider) {
  return { id: ITEM, media, source: provider ? { provider, id: "video" } : null };
}

test("a screenshot opens its item at its time, and one of a version alone opens that version", () => {
  const shot = { item: ITEM, version: null, seconds: 62.916_667, saved: true, playable: true };
  assert.deepEqual(opened(screenshotHref(shot)), { ...onItem, start: 62.916_667 });
  assert.deepEqual(opened(screenshotHref({ ...shot, version: VERSION, seconds: 3.5 })), {
    ...onItem,
    version: VERSION,
    start: 3.5,
  });
  // The PNG may be gone while the moment still plays.
  assert.deepEqual(opened(screenshotHref({ ...shot, saved: false })).start, 62.916_667);
  assert.equal(screenshotHref({ ...shot, playable: false }), undefined);
});

test("the first frame and a time too small to write in digits open the start", () => {
  const shot = { item: ITEM, version: null, playable: true };
  for (const seconds of [0, 1e-7, null])
    assert.equal(opened(screenshotHref({ ...shot, seconds })).start, 0);
});

test("a clip opens on the item, or on the version that holds it after a promotion", () => {
  assert.deepEqual(opened(clipHref(ITEM, { version: null, start: 754 })), {
    ...onItem,
    start: 754,
  });
  assert.deepEqual(opened(clipHref(ITEM, { version: VERSION, start: 15.5 })), {
    ...onItem,
    version: VERSION,
    start: 15.5,
  });
});

test("a note opens at its first time, and each time opens its own moment", () => {
  const notes = "세트 99:99 아님\n12:34 첫 곡, 1:02:10 앙코르";
  assert.equal(firstTime(notes), 754);
  const saved = item("saved");
  const starts = notes
    .split(TIME)
    .map(firstTime)
    .filter((seconds) => seconds !== undefined)
    .map((seconds) => opened(noteHref(saved, seconds)));
  assert.deepEqual(starts, [
    { ...onItem, start: 754, notes: true },
    { ...onItem, start: 3730, notes: true },
  ]);
  assert.equal(firstTime("0:00 시작"), 0);
  assert.deepEqual(opened(noteHref(saved, 0)).start, 0);
});

test("a note without a time opens the item where it was left", () => {
  assert.equal(firstTime("다시 듣기"), undefined);
  assert.deepEqual(opened(noteHref(item("saved"), undefined)), { ...onItem, notes: true });
});

test("a note opens online without media, and nowhere when nothing plays", () => {
  assert.deepEqual(opened(noteHref(item("metadataOnly", "youtube"), 754)), {
    ...onItem,
    online: true,
    start: 754,
    notes: true,
  });
  assert.equal(noteHref(item("fileMissing", "youtube"), 754), undefined);
  assert.equal(noteHref(item("metadataOnly"), 754), undefined);
});

test("search and Downloads links still open the timeline", () => {
  const found = routeFromHash(`#play/${ITEM}/online@12.5/transcript/ja%20auto/joined`);
  assert.deepEqual(
    { start: found.start, transcript: found.transcript, notes: found.notes },
    { start: 12.5, transcript: { source: "ja auto", joined: true }, notes: false },
  );
  assert.equal(routeFromHash(`#play/${ITEM}/overview`).overview, true);
});
