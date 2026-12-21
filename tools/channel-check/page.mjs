// Times the channel page in a built app on the Archive that `channel-check seed` made.
//
// Seed the checkout's own Archive and Workspaces, FERMATA_ARCHIVE and FERMATA_WORKSPACE below. The
// page opens on 동영상, half of the channel's items.
//
//   node tools/dev/run.mjs paths
//   CARGO_PROFILE_DEV_OPT_LEVEL=2 node tools/dev/run.mjs cargo build -p fermata --features custom-protocol
//   node tools/channel-check/page.mjs <fermata.exe> [rounds]
//
// Only a debug build works. A release build ignores FERMATA_ARCHIVE and opens the real Archive.
import { spawn } from "node:child_process";
import { realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { checkout } from "../dev/checkout.mjs";
import { toolsFolder } from "../dev/sidecars.mjs";

const PORT = 9333;
const [exe, rounds = "5"] = process.argv.slice(2);
if (!exe || /[\\/]release[\\/]/.test(exe)) throw new Error("usage: page.mjs <debug fermata.exe>");
const root = realpathSync.native(process.cwd());
const { chromium } = createRequire(join(root, ".agents/node_modules/"))("playwright-core");
const app = spawn(exe, {
  stdio: "ignore",
  env: {
    ...process.env,
    ...checkout(root),
    FERMATA_TOOLS: toolsFolder(),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
  },
});

async function connect() {
  for (let tries = 0; tries < 60; tries++) {
    try {
      const browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`);
      const page = browser
        .contexts()[0]
        .pages()
        .find((page) => page.url().includes("tauri.localhost"));
      if (page) return page;
      await browser.close();
    } catch {
      // The WebView has not started yet.
    }
    await sleep(250);
  }
  throw new Error("the app did not open its page");
}

/** Opens the largest channel from the channel list and waits until the first screen shows. */
async function open() {
  const settle = () => new Promise((done) => setTimeout(done, 400));
  const links = () => [...document.querySelectorAll('main a[href^="#channel/"]')];
  location.hash = "#channels";
  do await settle();
  while (!links().length);
  const link = links().sort((a, b) => count(b) - count(a))[0];
  function count(link) {
    return Number(link.textContent.match(/항목 ([\d,]+)개/)?.[1].replace(",", "") ?? 0);
  }
  let blocked = 0;
  const tasks = new PerformanceObserver((list) => {
    for (const task of list.getEntries()) blocked += task.duration;
  });
  tasks.observe({ entryTypes: ["longtask"] });
  performance.clearResourceTimings();
  const start = performance.now();
  const frame = () => new Promise(requestAnimationFrame);
  const since = () => Math.round(performance.now() - start);
  link.click();
  const cards = () => document.querySelectorAll('main li a[href^="#play/"]');
  while (!cards().length) await frame();
  await frame();
  const firstCards = since();
  const visible = () =>
    [...document.querySelectorAll("main li img")].filter((image) => {
      const box = image.getBoundingClientRect();
      return box.top < innerHeight && box.bottom > 0;
    });
  while (!visible().length || visible().some((image) => !image.complete)) await frame();
  const firstScreen = since();
  await settle();
  tasks.disconnect();
  const main = document.querySelector("main");
  // Scrolls the whole list in steps of a screen, and counts the frames that came late.
  let last = performance.now();
  const gaps = [];
  for (let at = 0; at < main.scrollHeight && gaps.length < 120; at += main.clientHeight / 2) {
    main.scrollTop = at;
    await frame();
    const now = performance.now();
    gaps.push(now - last);
    last = now;
  }
  main.scrollTop = 0;
  return {
    firstCards,
    firstScreen,
    blocked: Math.round(blocked),
    nodes: document.querySelectorAll("*").length,
    cards: cards().length,
    slowestFrame: Math.round(Math.max(...gaps)),
  };
}

try {
  const page = await connect();
  await page.waitForSelector('nav a[href^="#channel/"], a[href="#channels"]');
  await sleep(1500);
  const results = [];
  for (let round = 0; round < Number(rounds); round++) results.push(await page.evaluate(open));
  console.table(results);
} finally {
  app.kill();
}
