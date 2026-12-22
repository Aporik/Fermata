// Starts, checks and stops a disposable Fermata for verification. Run it from the repo root.
//
//   app.mjs build                    build the UI and the debug app of this checkout
//   app.mjs launch <run> [--online]  start the app on an empty Archive with sample media
//   app.mjs doctor <run>             say whether the run is worth driving, without changing it
//   app.mjs ui <run> <args...>       run playwright-cli on the app's window
//   app.mjs pick <run> [path...]     answer the next file dialogs with these paths, by default the media
//   app.mjs see <run> <text>         wait up to 15 seconds until the page's snapshot has the text
//   app.mjs gone <run> <text>        wait until it no longer has it
//   app.mjs files <run> [text]       list the Archive's files whose path has the text, with sizes
//   app.mjs prove <run> <name>       save the snapshot, a screenshot and the file list as proof
//   app.mjs stop <run>               stop the app and delete the run, except its proof
//
// Only a debug build takes its Archive from FERMATA_ARCHIVE. A release build would open the
// person's real one, so this script never runs it.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  openSync,
  readFileSync,
  readdirSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { join, relative } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { checkout, devCache } from "../../../../tools/dev/checkout.mjs";
import { toolsFolder } from "../../../../tools/dev/sidecars.mjs";

const root = realpathSync.native(fileURLToPath(new URL("../../../../", import.meta.url)));
const env = checkout(root);
const exe = join(env.CARGO_TARGET_DIR, "debug", "fermata.exe");
const [command, run, ...rest] = process.argv.slice(2);

const CHANNEL = { id: `UC${"v".repeat(22)}`, name: "검증 채널" };
const VIDEOS = [
  { id: "verifysong1", title: "검증 노래 방송", hz: 440, line: "고래가 노래해요" },
  { id: "verifytalk1", title: "검증 잡담 방송", hz: 660, line: "오늘은 버섯 이야기예요" },
];

function fail(message) {
  console.error(message);
  process.exit(1);
}

function folders() {
  if (!/^[a-z0-9][a-z0-9-]{0,30}$/.test(run ?? "")) {
    fail("Name the run with lowercase letters, digits and hyphens, such as import-1.");
  }
  const home = join(devCache(), "verify", run);
  return {
    home,
    state: join(home, "run.json"),
    archive: join(home, "archive"),
    data: join(home, "data"),
    media: join(home, "media"),
    webview: join(home, "webview"),
    proof: join(home, "proof"),
  };
}

const readState = (paths) =>
  existsSync(paths.state) ? JSON.parse(readFileSync(paths.state, "utf8")) : undefined;

/** The path and start time of process `pid`, which together prove that this run started it. */
function processOf(pid) {
  const script = `$p = Get-Process -Id ${pid} -ErrorAction SilentlyContinue; if ($p) { "$($p.Path)|$($p.StartTime.ToFileTimeUtc())" }`;
  const out = execFileSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" });
  return out.trim() || undefined;
}

/** The newest change to what the app is built from, committed or not. */
function newestSource() {
  const files = execFileSync(
    "git",
    [
      "ls-files",
      "-co",
      "--exclude-standard",
      "--",
      "src",
      "src-tauri",
      "crates",
      "index.html",
      "vite.config.ts",
      "Cargo.lock",
      "pnpm-lock.yaml",
    ],
    { cwd: root, encoding: "utf8" },
  );
  return files
    .split("\n")
    .filter(
      (file) =>
        file && !/(\.test\.mjs|tests?\.rs|\.md)$|\/(tests|examples|licenses)\//.test(file),
    )
    .map((file) => ({ file, at: statSync(join(root, file), { throwIfNoEntry: false })?.mtimeMs }))
    .filter(({ at }) => at)
    .reduce((newest, next) => (next.at > newest.at ? next : newest));
}

function build() {
  const step = (program, args) => {
    const { status } = spawnSync(program, args, { cwd: root, stdio: "inherit", shell: true });
    if (status) process.exit(status);
  };
  step("mise", ["exec", "--", "node", "tools/dev/run.mjs", "sidecars"]);
  // Cargo embeds the UI, so it has to be built first.
  step("mise", ["exec", "--", "pnpm", "exec", "vp", "build", "--mode", "desktop"]);
  const cargo = "node tools/dev/run.mjs cargo build --locked -p fermata --features custom-protocol";
  step("mise", ["exec", "--", ...cargo.split(" ")]);
}

/** Writes two short videos with the files that yt-dlp leaves beside them. */
function writeMedia(folder) {
  mkdirSync(folder, { recursive: true });
  const ffmpeg = join(toolsFolder(), "ffmpeg.exe");
  VIDEOS.forEach(({ id, title, hz, line }, index) => {
    const stem = join(folder, `${title} [${id}]`);
    execFileSync(ffmpeg, [
      ...["-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=60"],
      ...["-f", "lavfi", "-i", `sine=frequency=${hz}:duration=60`],
      ...["-c:v", "libopenh264", "-g", "30", "-c:a", "aac", `${stem}.mp4`],
    ]);
    execFileSync(ffmpeg, [
      ...["-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:duration=1"],
      ...["-frames:v", "1", `${stem}.jpg`],
    ]);
    writeFileSync(`${stem}.ko.vtt`, `WEBVTT\n\n00:00:10.000 --> 00:00:20.000\n${line}\n`);
    const info = {
      id,
      title,
      description: `${title} 설명이에요.\n0:30 두 번째 부분`,
      timestamp: 1_790_000_000 + index * 86_400,
      duration: 60,
      channel_id: CHANNEL.id,
      channel: CHANNEL.name,
      extractor_key: "Youtube",
      // Without a language the app takes the speech for Japanese and shows no Korean captions.
      language: "ko",
    };
    writeFileSync(`${stem}.info.json`, JSON.stringify(info));
  });
}

const cli = join(root, ".agents", "node_modules", "@playwright", "cli", "playwright-cli.js");

/** Runs playwright-cli on the session named after the run. */
function ui(...args) {
  const { status, stdout } = spawnSync(process.execPath, [cli, `--session=${run}`, ...args], {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  process.stdout.write(stdout);
  // playwright-cli prints a failed action and still exits 0.
  if (status || stdout.includes("### Error")) process.exitCode = 1;
}

const snapshot = () =>
  execFileSync(process.execPath, [cli, `--session=${run}`, "snapshot"], {
    cwd: root,
    encoding: "utf8",
  });

/** Waits until the snapshot has `text`, or no longer has it. Prints the lines that have it. */
async function wait(text, wanted) {
  if (!text) fail(`usage: app.mjs ${command} <run> <text>`);
  let lines = [];
  for (const end = Date.now() + 15_000; Date.now() < end; await sleep(250)) {
    lines = snapshot()
      .split("\n")
      .filter((line) => line.includes(text));
    if (lines.length > 0 === wanted) break;
  }
  if (lines.length) console.log(lines.map((line) => line.trim()).join("\n"));
  if (lines.length > 0 !== wanted) fail(`FAIL: "${text}" is ${wanted ? "not" : "still"} there`);
  if (!wanted) console.log(`"${text}" is gone`);
}

/** Answers the file dialog, which belongs to Windows and which no page tool can reach. */
function pick() {
  const paths = rest.length ? rest : [folders().media];
  ui(
    "route",
    "http://ipc.localhost/pick_import_sources",
    `--body=${JSON.stringify(paths)}`,
    "--content-type=application/json",
    "--allow-origin=*",
    "--header=Tauri-Response: ok",
    "--header=Access-Control-Expose-Headers: Tauri-Response",
  );
}

async function freePort() {
  const server = createServer().listen(0, "127.0.0.1");
  await new Promise((done) => server.once("listening", done));
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  return port;
}

/** The app's page on `port`, once its WebView answers. */
async function appPage(port) {
  try {
    const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    return pages.find(({ url }) => url.startsWith("http://tauri.localhost"));
  } catch {
    return undefined;
  }
}

async function launch() {
  const paths = folders();
  if (existsSync(paths.home)) fail(`${paths.home} exists. Pick another name, or stop that run.`);
  if (!existsSync(exe)) fail("Build first: app.mjs build");
  writeMedia(paths.media);
  mkdirSync(paths.proof);
  const port = await freePort();
  const online = rest.includes("--online");
  // Nothing listens on the discard port, so every request outside this PC fails at once.
  const nowhere = "http://127.0.0.1:9";
  const log = openSync(join(paths.proof, "app.log"), "a");
  const app = spawn(exe, {
    cwd: paths.home,
    detached: true,
    stdio: ["ignore", log, log],
    env: {
      ...process.env,
      FERMATA_ARCHIVE: paths.archive,
      FERMATA_WORKSPACE: join(paths.data, "workspaces"),
      FERMATA_TOOLS: toolsFolder(),
      WEBVIEW2_USER_DATA_FOLDER: paths.webview,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}${online ? "" : ` --proxy-server=${nowhere}`}`,
      ...(online ? {} : { HTTP_PROXY: nowhere, HTTPS_PROXY: nowhere, ALL_PROXY: nowhere }),
    },
  });
  app.unref();
  const state = { pid: app.pid, process: processOf(app.pid), port, online };
  writeFileSync(paths.state, JSON.stringify(state));
  for (let tries = 0; tries < 120 && !(await appPage(port)); tries++) await sleep(250);
  ui("attach", `--cdp=http://127.0.0.1:${port}`);
  await doctor();
}

async function doctor() {
  const paths = folders();
  const state = readState(paths);
  if (!state) fail(`No run is named ${run}.`);
  const page = await appPage(state.port);
  const built = statSync(exe, { throwIfNoEntry: false })?.mtimeMs ?? 0;
  const source = newestSource();
  const checks = [
    ["process", processOf(state.pid) === state.process, `pid ${state.pid}`],
    ["window", !!page, page?.url ?? `nothing answers on port ${state.port}`],
    ["archive", existsSync(join(paths.archive, "archive.json")), paths.archive],
    [
      "build",
      built >= source.at,
      built >= source.at ? exe : `${source.file} is newer. Build and launch again`,
    ],
  ];
  for (const [name, ok, detail] of checks) console.log(`${ok ? "ok  " : "FAIL"} ${name}: ${detail}`);
  console.log(`     network: ${state.online ? "on" : "off"}`);
  console.log(`     media: ${paths.media}`);
  console.log(`     proof: ${paths.proof}`);
  if (checks.some(([, ok]) => !ok)) process.exitCode = 1;
}

function listFiles(text = "") {
  const { archive } = folders();
  return readdirSync(archive, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name))
    .filter((path) => relative(archive, path).includes(text))
    .map((path) => `${statSync(path).size}\t${relative(archive, path)}`)
    .join("\n");
}

function prove() {
  const [name] = rest;
  if (!name) fail("usage: app.mjs prove <run> <name>");
  const at = join(folders().proof, name);
  writeFileSync(`${at}.txt`, `${snapshot()}\n${listFiles()}\n`);
  ui("screenshot", `--filename=${at}.png`);
}

async function stop() {
  const paths = folders();
  const state = readState(paths);
  if (!state) fail(`No run is named ${run}.`);
  ui("detach");
  // Windows reuses process IDs, so stop only the process that this run started.
  if (processOf(state.pid) === state.process) {
    execFileSync("taskkill", ["/PID", String(state.pid), "/T", "/F"], { stdio: "ignore" });
  }
  for (const name of readdirSync(paths.home)) {
    if (name === "proof") continue;
    // The WebView's processes let go of their files a moment after the app ends.
    rmSync(join(paths.home, name), { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
  }
  console.log(`Stopped ${run}. Proof stays in ${paths.proof}`);
}

const commands = {
  build,
  launch,
  doctor,
  ui: () => ui(...rest),
  pick,
  see: () => wait(rest[0], true),
  gone: () => wait(rest[0], false),
  files: () => console.log(listFiles(rest[0]) || "no files"),
  prove,
  stop,
};
if (!commands[command]) fail(`usage: app.mjs ${Object.keys(commands).join("|")} <run>`);
await commands[command]();
