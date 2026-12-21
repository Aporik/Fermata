import assert from "node:assert/strict";
import test from "node:test";
import { runInNewContext } from "node:vm";
import { build } from "vite";

const command = "start_import";

async function bundle(mode, modules) {
  const entry = {
    name: "test-entry",
    enforce: "pre",
    resolveId: (id) => (modules?.[id] ? `${process.cwd()}/src/${id}.ts` : undefined),
    load: (id) => modules?.[id.match(/\/src\/([^/]+)\.ts$/)?.[1]],
  };
  const { output } = await build({
    mode,
    logLevel: "silent",
    plugins: modules && [entry],
    build: { write: false, rolldownOptions: modules && { input: "entry" } },
  });
  return output.map((file) => file.code ?? "").join("\n");
}

test("only the desktop build calls the Rust command", async () => {
  assert.ok((await bundle("desktop")).includes(command));
  const preview = await bundle("preview");
  assert.ok(!preview.includes(command));
  assert.ok(!preview.includes("__TAURI"));
});

test("the preview accepts a type-only import of the bindings", async () => {
  const code = await bundle("preview", {
    entry: `import type { ChannelDetails } from "./desktop/bindings";
      const channel: ChannelDetails = { name: "type-only", items: [] };
      console.log(channel);`,
  });
  assert.match(code, /type-only/);
});

for (const desktopModule of ["./desktop/bindings", "@tauri-apps/api/core"]) {
  test(`the preview rejects an indirect runtime import of ${desktopModule}`, async () => {
    const modules = {
      entry: `import "helper";`,
      helper: `import * as desktop from "${desktopModule}"; console.log(desktop);`,
    };
    await bundle("desktop", modules);
    await assert.rejects(bundle("preview", modules), (error) => {
      assert.ok(error.message.includes(`cannot load desktop module "${desktopModule}"`));
      assert.match(error.message, /src\/helper\.ts/);
      return true;
    });
  });
}

test("a build without a known mode fails", async () => {
  await assert.rejects(bundle("production"), /src\/production\/main\.tsx/);
});

test("the public player follows the requested start, reported speed and final state", async () => {
  const code = await bundle("preview", {
    entry: `import { Embed } from "./player/online/embed";
      globalThis.player = new Embed(host, "", "example", 12.75, events);`,
  });
  let now = 0;
  let tick;
  let ends = 0;
  const seeks = [];
  const rates = [];
  const source = {
    postMessage(data) {
      const { func, args } = JSON.parse(data);
      if (func === "seekTo") seeks.push(args[0]);
    },
  };
  const page = {
    performance: { now: () => now },
    location: { origin: "http://localhost" },
    document: { createElement: () => ({ contentWindow: source, remove() {} }) },
    host: { append() {} },
    events: {
      onPlaying() {},
      onTime() {},
      onRate: (rate) => rates.push(rate),
      onEnded: () => ends++,
    },
    addEventListener: (_, receive) => {
      page.send = (event, info) =>
        receive({
          origin: "https://www.youtube-nocookie.com",
          source,
          data: JSON.stringify({ event, info }),
        });
    },
    removeEventListener() {},
    URLSearchParams,
    setTimeout,
    clearTimeout,
    setInterval(run) {
      tick = run;
    },
    clearInterval() {},
  };
  runInNewContext(code, page);
  try {
    page.send("initialDelivery", { currentTime: 0, playerState: -1 });
    assert.equal(page.player.position, 12.75);
    page.send("onReady");
    page.send("infoDelivery", { currentTime: 12, playerState: 1 });
    page.send("infoDelivery", { currentTime: 12, playerState: 1 });
    assert.deepEqual(seeks, [12.75, 12.75]);
    page.player.setRate(3);
    page.send("infoDelivery", { currentTime: 12.75, playbackRate: 2 });
    now += 250;
    assert.deepEqual(rates, [2]);
    assert.equal(page.player.position, 13.25);

    // A stale end gives way to playback. An end with no follow-up must still finish.
    page.player.seek(20);
    page.send("infoDelivery", { currentTime: 20, playerState: 0 });
    page.send("infoDelivery", { currentTime: 20, playerState: 1 });
    now += 1250;
    tick();
    assert.equal(ends, 0);
    page.player.seek(30);
    page.send("infoDelivery", { currentTime: 22.5, playerState: 0 });
    tick();
    assert.equal(ends, 0);
    now += 1250;
    tick();
    assert.equal(ends, 1);
  } finally {
    page.player.dispose();
  }
});

test("a broadcast plays at its live edge, and again after a pause", async () => {
  const code = await bundle("preview", {
    entry: `import { Embed } from "./player/online/embed";
      globalThis.player = new Embed(host, "", "example", undefined, events, { live: true });`,
  });
  const sent = [];
  const source = {
    postMessage(data) {
      const { func, args } = JSON.parse(data);
      if (func) sent.push([func, ...args]);
    },
  };
  let frame;
  const page = {
    performance: { now: () => 0 },
    location: { origin: "http://localhost" },
    document: { createElement: () => (frame = { contentWindow: source, remove() {} }) },
    host: { append() {} },
    events: { onPlaying() {}, onTime() {}, onRate() {}, onEnded() {}, onLength() {} },
    addEventListener: (_, receive) => {
      page.send = (event, info) =>
        receive({
          origin: "https://www.youtube-nocookie.com",
          source,
          data: JSON.stringify({ event, info }),
        });
    },
    removeEventListener() {},
    URLSearchParams,
    setTimeout,
    clearTimeout,
    setInterval() {},
    clearInterval() {},
  };
  runInNewContext(code, page);
  try {
    assert.equal(new URL(frame.src).searchParams.has("start"), false);
    page.send("onReady");
    page.send("infoDelivery", { currentTime: 7200, duration: 7205, playerState: 1 });
    assert.deepEqual(sent, []);
    page.player.pause();
    page.player.play();
    assert.deepEqual(sent, [["pauseVideo"], ["seekTo", 1e9, true], ["playVideo"]]);
  } finally {
    page.player.dispose();
  }
});
