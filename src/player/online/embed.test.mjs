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
const { Embed } = await import("./embed.ts");

// The page around the embed, whose test process is its own.
const page = new EventTarget();
const contentWindow = { postMessage() {} };
globalThis.location = { origin: "http://tauri.localhost" };
globalThis.document = { createElement: () => ({ contentWindow, remove() {} }) };
globalThis.addEventListener = page.addEventListener.bind(page);
globalThis.removeEventListener = page.removeEventListener.bind(page);

const UNSTARTED = -1;
const PLAYING = 1;

/** An embed that answered, with `errors` counting its failures. */
function answered(t) {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  const found = { errors: 0 };
  const embed = new Embed({ append() {} }, "", "video", 0, {
    onPlaying() {},
    onTime() {},
    onLength() {},
    onEnded() {},
    onRate() {},
    onError: () => found.errors++,
  });
  t.after(() => embed.dispose());
  const send = (event, info) =>
    page.dispatchEvent(
      Object.assign(new Event("message"), {
        origin: "https://www.youtube-nocookie.com",
        source: contentWindow,
        data: JSON.stringify({ event, info }),
      }),
    );
  send("onReady", null);
  /** What YouTube reports of a broadcast, which has a stream only once it airs. */
  found.broadcast = (airs, playerState) =>
    send("infoDelivery", {
      playerState,
      videoData: { title: "title", isLive: true, isManifestless: airs },
    });
  found.send = send;
  return found;
}

test("a waiting room stays until its broadcast plays", (t) => {
  const embed = answered(t);
  embed.broadcast(false, UNSTARTED);
  t.mock.timers.tick(60 * 60_000);
  assert.equal(embed.errors, 0);

  embed.broadcast(true, PLAYING);
  t.mock.timers.tick(60_000);
  assert.equal(embed.errors, 0);
});

test("a waiting room that YouTube refuses fails", (t) => {
  const embed = answered(t);
  embed.broadcast(false, UNSTARTED);
  embed.send("onError", 150);
  assert.equal(embed.errors, 1);
});

test("a broadcast that airs and does not play fails, however often it reports", (t) => {
  const embed = answered(t);
  embed.broadcast(false, UNSTARTED);
  t.mock.timers.tick(60_000);
  for (let second = 0; second < 15; second++) {
    embed.broadcast(true, UNSTARTED);
    assert.equal(embed.errors, 0);
    t.mock.timers.tick(1_000);
  }
  assert.equal(embed.errors, 1);
});

test("a video that does not play fails", (t) => {
  const embed = answered(t);
  embed.send("infoDelivery", {
    playerState: UNSTARTED,
    videoData: { title: "title", isLive: false, isManifestless: false },
  });
  t.mock.timers.tick(15_000);
  assert.equal(embed.errors, 1);
});
