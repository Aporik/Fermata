import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { takeScreenshot } from "./screenshot.ts";

/** Encodes each canvas only when told, as a large PNG takes a while. */
let encoded = [];
let drawn = [];
let copy = () => Promise.resolve();
globalThis.document = {
  createElement: () => ({
    getContext: () => ({ drawImage: (element) => drawn.push(element.frame) }),
    toBlob: (done) => encoded.push(done),
  }),
};
globalThis.ClipboardItem = class {};
Object.defineProperty(globalThis, "navigator", {
  value: { clipboard: { write: () => copy() } },
});

afterEach(() => {
  encoded = [];
  drawn = [];
  copy = () => Promise.resolve();
});

const engine = (frame, position) => ({ picture: { videoWidth: 64, frame }, position });

test("the item, version and clock are the frame's, whatever plays once the PNG is ready", async () => {
  const page = { item: "first", version: "alone" };
  const playing = engine("frame", 62.9);
  const saved = [];
  const taken = takeScreenshot(playing, async (png, seconds) => {
    const moment = { ...page, seconds };
    saved.push([moment, await png]);
  });
  // Playback goes on, and the next item opens, while the PNG is encoded.
  playing.position = 70;
  page.item = "second";
  page.version = null;
  encoded[0]("png");
  assert.equal(await taken, "done");
  assert.deepEqual(drawn, ["frame"]);
  assert.deepEqual(saved, [[{ item: "first", version: "alone", seconds: 62.9 }, "png"]]);
});

test("a failed encode or save is told apart from a failed copy", async () => {
  const save = async (png) => {
    await png;
  };
  const unencoded = takeScreenshot(engine("frame", 1), save);
  encoded[0](null);
  assert.equal(await unencoded, "notSaved");

  copy = () => Promise.reject(new Error("denied"));
  const uncopied = takeScreenshot(engine("frame", 1), save);
  encoded[1]("png");
  assert.equal(await uncopied, "notCopied");
});

test("nothing is saved before the picture is there", async () => {
  const save = () => assert.fail("saved");
  assert.equal(await takeScreenshot({ picture: undefined, position: 0 }, save), undefined);
  assert.equal(await takeScreenshot({ picture: { videoWidth: 0 }, position: 0 }, save), undefined);
});
