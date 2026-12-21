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
const { handOver } = await import("./hand-over.ts");
const { barSeconds } = await import("./program.ts");

const message = (id, at) => ({ id, at });
const lines = [message("a", 100_000), message("b", 200_000), message("c", 300_000)];

/** A 10-minute recording that began a minute into its broadcast, with `lines` of chat. */
function saved({ playable = {}, chat = { map: [] }, messages = lines } = {}) {
  const asked = [];
  return {
    asked,
    playable: async () => ({
      version: "v",
      seekable: true,
      youtube: "video",
      duration: null,
      program: {
        length: 660,
        pieces: [{ start: 60, end: 660, version: "v", at: 0, sound: null, broadcast: 60 }],
      },
      ...playable,
    }),
    mediaUrl: () => "file",
    chat: {
      open: async () => chat,
      window: async (_, at) => {
        asked.push(at);
        return { total: messages.length, messages };
      },
    },
  };
}

test("a followed broadcast stands at its newest message", async () => {
  const source = saved();
  const found = await handOver("item", source, () => ({ at: 300_000 }));
  assert.equal(found.seconds, 300);
  assert.deepEqual(source.asked, [300_000]);
  assert.equal(found.start.reading, undefined);
});

test("a message being read stays, or the one before when the reads left it out", async () => {
  const reading = { id: "a", top: 80, at: 100_000 };
  const source = saved();
  const found = await handOver("item", source, () => ({ at: 300_000, reading }));
  assert.equal(found.seconds, 300);
  assert.deepEqual(source.asked, [100_000]);
  assert.equal(found.start.reading, reading);

  const spots = [
    { at: 300_000, reading },
    { at: 300_000, reading: { id: "far", top: 0, at: 5_000 } },
  ];
  const moved = await handOver("item", saved(), () => spots.shift());
  assert.equal(moved.start.reading, reading);
});

test("a place in a gap moves on to where the player goes", async () => {
  const pieces = [
    { start: 0, end: 280, version: "v", at: 0, sound: null, broadcast: 0 },
    { start: 320, end: 660, version: "v", at: 280, sound: null, broadcast: 320 },
  ];
  const source = saved({ playable: { program: { length: 660, pieces } } });
  assert.equal((await handOver("item", source, () => ({ at: 300_000 }))).seconds, 320);
});

test("without a time from chat the item stands before its end", async () => {
  const none = await handOver("item", saved({ chat: null }), () => ({ at: undefined }));
  assert.deepEqual([none.seconds, none.chat, none.start], [659, null, undefined]);
  // A stream that has run for months saturates chat's clock.
  const months = await handOver("item", saved(), () => ({ at: 2 ** 31 - 1 }));
  assert.equal(months.seconds, 659);
  const unknown = saved({ playable: { program: null } });
  assert.equal((await handOver("item", unknown, () => undefined)).seconds, 0);
});

test("chat that shows nothing is not opened, and no media leaves the page as it is", async () => {
  const empty = await handOver("item", saved({ messages: [] }), () => ({ at: 300_000 }));
  assert.deepEqual([empty.chat, empty.start], [null, undefined]);
  for (const playable of [{ version: null }, { seekable: false }])
    assert.equal(await handOver("item", saved({ playable }), () => undefined), undefined);
});

test("the online video goes on at the same place of what was saved", () => {
  assert.equal(barSeconds({ program: null, version: "vod" }, 75), 75);
  const piece = (version, start, end, at) => ({ version, start, end, at });
  // A recording holds the start of the broadcast, which the saved video lacks.
  const program = {
    pieces: [piece("recording", 0, 40, 5), piece("vod", 40, 100, 0), piece("vod", 130, 190, 60)],
  };
  assert.equal(barSeconds({ program, version: "vod" }, 0), 40);
  assert.equal(barSeconds({ program, version: "vod" }, 75), 145);
  assert.equal(barSeconds({ program, version: "vod" }, 500), 190);
});
