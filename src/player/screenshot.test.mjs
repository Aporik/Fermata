import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { takeScreenshot } from "./screenshot.ts";

let copy = () => Promise.resolve();
globalThis.ClipboardItem = class {};
Object.defineProperty(globalThis, "navigator", {
  value: { clipboard: { write: () => copy() } },
});

afterEach(() => {
  copy = () => Promise.resolve();
});

const engine = (png, position) => ({ frame: () => png, position });

test("the item, version and clock are the frame's, whatever plays once the PNG is ready", async () => {
  const page = { item: "first", version: "alone" };
  const { promise, resolve } = Promise.withResolvers();
  const playing = engine(promise, 62.9);
  const saved = [];
  const taken = takeScreenshot(playing, async (png, seconds) => {
    const moment = { ...page, seconds };
    saved.push([moment, await png]);
  });
  // Playback goes on, and the next item opens, while the PNG is made.
  playing.position = 70;
  page.item = "second";
  page.version = null;
  resolve("png");
  assert.equal(await taken, "done");
  assert.deepEqual(saved, [[{ item: "first", version: "alone", seconds: 62.9 }, "png"]]);
});

test("a failed frame or save is told apart from a failed copy", async () => {
  const save = async (png) => {
    await png;
  };
  const failed = engine(Promise.reject(new Error("no frame")), 1);
  assert.equal(await takeScreenshot(failed, save), "notSaved");

  copy = () => Promise.reject(new Error("denied"));
  assert.equal(await takeScreenshot(engine(Promise.resolve("png"), 1), save), "notCopied");
});

test("nothing is saved before the picture is there", async () => {
  const save = () => assert.fail("saved");
  assert.equal(await takeScreenshot(engine(undefined, 0), save), undefined);
  assert.equal(await takeScreenshot({ position: 0 }, save), undefined);
});
