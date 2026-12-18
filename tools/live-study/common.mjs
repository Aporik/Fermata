// Programs, processes, logs, and secrets shared by the live study commands.

import { spawn, spawnSync } from "node:child_process";
import {
  appendFileSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  rmSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { checkoutHome } from "../dev/checkout.mjs";
import { toolsFolder } from "../dev/sidecars.mjs";

export const repo = realpathSync.native(resolve(dirname(fileURLToPath(import.meta.url)), "../.."));
const extension = process.platform === "win32" ? ".exe" : "";

/** A program that the app bundles, from the checkout's sidecar folder. */
export function bundled(name) {
  const path = join(toolsFolder(), `${name}${extension}`);
  if (!existsSync(path)) throw new Error(`${name} is missing. Run \`mise run setup\`.`);
  return path;
}

/**
 * The yt-dlp that a save would resolve: the active or previous download of this checkout's
 * development app, then of the installed app, then the bundled copy. Copied into `temp`, so an
 * update in either app cannot remove it mid-run.
 */
export function resolveYtDlp(temp) {
  const folders = [join(checkoutHome(repo).home, "tools", "yt-dlp")];
  if (process.env.LOCALAPPDATA) {
    folders.push(join(process.env.LOCALAPPDATA, "app.fermata.desktop", "tools", "yt-dlp"));
  }
  let found = { path: bundled("yt-dlp"), source: "bundled" };
  search: for (const folder of folders) {
    let record;
    try {
      record = JSON.parse(readFileSync(join(folder, "active.json"), "utf8"));
    } catch {
      continue;
    }
    if (record.channel === "bundled") continue;
    for (const install of [record.active, record.previous]) {
      if (!/^\d+(\.\d+)*$/.test(install?.tag ?? "")) continue;
      const path = join(folder, install.tag, `yt-dlp${extension}`);
      if (existsSync(path)) {
        found = { path, source: `${install.repo} ${install.tag}` };
        break search;
      }
    }
  }
  mkdirSync(temp, { recursive: true });
  const copy = join(temp, `yt-dlp${extension}`);
  copyFileSync(found.path, copy);
  return { path: copy, source: found.source };
}

/** Arguments that make yt-dlp run as the app runs it: no configuration, updates, or plugins. */
export function ytDlpArgs({ cookies } = {}) {
  return [
    "--ignore-config",
    "--no-plugin-dirs",
    "--no-remote-components",
    "--no-update",
    "--no-cache-dir",
    "--no-cookies-from-browser",
    "--no-js-runtimes",
    "--js-runtimes",
    `deno:${bundled("deno")}`,
    "--ffmpeg-location",
    toolsFolder(),
    ...(cookies ? ["--cookies", cookies] : ["--no-cookies"]),
    "--no-playlist",
    "--newline",
  ];
}

/** The environment for yt-dlp, whose Windows build unpacks itself into `temp`. */
export function ytDlpEnv(temp) {
  return {
    ...process.env,
    TEMP: temp,
    TMP: temp,
    TMPDIR: temp,
    PYTHONIOENCODING: "utf-8",
    DENO_DIR: join(temp, "deno"),
    DENO_NO_UPDATE_CHECK: "1",
  };
}

/**
 * Copies a Netscape cookie file into `temp` for one yt-dlp run, because yt-dlp rewrites it. The
 * copy goes when `temp` does. Nothing logs the path or the contents.
 */
export function cookieCopy(source, temp, name) {
  if (!source) return undefined;
  mkdirSync(temp, { recursive: true });
  const copy = join(temp, `${name}.cookies.txt`);
  copyFileSync(source, copy);
  return copy;
}

/** Removes a temporary folder, retrying while Windows still holds a program that just exited. */
export function removeTemp(path) {
  rmSync(path, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
}

/** Reads a secret from a file, or from stdin when `source` is `-`. */
export async function readSecret(source) {
  let text;
  if (source === "-") {
    const chunks = [];
    for await (const chunk of process.stdin) chunks.push(chunk);
    text = Buffer.concat(chunks).toString("utf8");
  } else {
    text = readFileSync(source, "utf8");
  }
  const secret = text.trim();
  if (!secret || /\s/.test(secret)) throw new Error("The key must be one line without spaces.");
  return secret;
}

/** Replaces each secret in `text` with a placeholder. */
export function redact(text, secrets = []) {
  let result = String(text);
  for (const secret of secrets) if (secret) result = result.split(secret).join("<redacted>");
  return result;
}

/**
 * Appends one JSON object per line to `path`, each with the time `t`, and prints a short form.
 * Every string passes through `redact` with `secrets`. `quiet` is a boolean or a predicate on the
 * event name that says which events stay out of the console.
 */
export function jsonLog(path, { secrets = [], quiet = false, prefix = "" } = {}) {
  mkdirSync(dirname(path), { recursive: true });
  return (event, fields = {}) => {
    const entry = { t: new Date().toISOString(), event, ...fields };
    const line = redact(JSON.stringify(entry), secrets);
    appendFileSync(path, `${line}\n`);
    if (!(typeof quiet === "function" ? quiet(event) : quiet))
      console.log(`${prefix}${redact(`${event} ${summarize(fields)}`, secrets)}`);
  };
}

function summarize(fields) {
  return Object.entries(fields)
    .map(([key, value]) => `${key}=${typeof value === "object" ? JSON.stringify(value) : value}`)
    .join(" ")
    .slice(0, 300);
}

/** Reads a JSON lines log, skipping a torn last line. */
export function readLog(path) {
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .split("\n")
    .filter(Boolean)
    .flatMap((line) => {
      try {
        return [JSON.parse(line)];
      } catch {
        return [];
      }
    });
}

/**
 * Starts `program` and logs each output line as an `out` event. `done` resolves with the exit
 * code and whether `stop` killed it. The log never sees the arguments, which may hold paths of
 * cookie copies.
 */
export function run(program, args, { log, env, cwd, describe }) {
  log("start", { program: describe ?? program });
  const child = spawn(program, args, {
    cwd,
    env,
    stdio: ["ignore", "pipe", "pipe"],
    detached: process.platform !== "win32",
    windowsHide: true,
  });
  let stopped = false;
  for (const [name, stream] of [
    ["stdout", child.stdout],
    ["stderr", child.stderr],
  ]) {
    createInterface({ input: stream }).on("line", (line) => {
      for (const part of line.split("\r"))
        if (part.trim()) log("out", { stream: name, line: part });
    });
  }
  const done = new Promise((resolveDone) => {
    child.on("error", (error) => {
      log("exit", { error: error.message, stopped });
      resolveDone({ code: null, stopped, error: error.message });
    });
    child.on("close", (code, signal) => {
      log("exit", { code, signal, stopped });
      resolveDone({ code, signal, stopped });
    });
  });
  return {
    child,
    done,
    stop() {
      if (child.exitCode !== null || child.signalCode !== null) return;
      stopped = true;
      killTree(child.pid);
    },
  };
}

/** Kills a process and every process it started. */
export function killTree(pid) {
  if (!pid) return;
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
  } else {
    try {
      process.kill(-pid, "SIGKILL");
    } catch {
      // Already gone.
    }
  }
}

/** Runs a program to completion and returns its stdout, or throws with its stderr's last lines. */
export function capture(program, args, options = {}) {
  return new Promise((resolveCapture, reject) => {
    const child = spawn(program, args, { ...options, windowsHide: true });
    const out = [];
    const err = [];
    child.stdout.on("data", (chunk) => out.push(chunk));
    child.stderr.on("data", (chunk) => err.push(chunk));
    child.on("error", reject);
    child.on("close", (code) => {
      const stdout = Buffer.concat(out).toString("utf8");
      const stderr = Buffer.concat(err).toString("utf8");
      if (code === 0) resolveCapture({ stdout, stderr });
      else {
        const tail = stderr.trim().split("\n").slice(-5).join("\n");
        reject(Object.assign(new Error(`exit ${code}: ${tail}`), { stdout, stderr, code }));
      }
    });
  });
}

/** The video ID in a watch, live, or short link. */
export function videoId(url) {
  const parsed = new URL(url);
  const id =
    parsed.searchParams.get("v") ??
    (parsed.hostname === "youtu.be" ? parsed.pathname.slice(1) : undefined) ??
    parsed.pathname.match(/^\/(?:live|shorts|embed)\/([\w-]{11})/)?.[1];
  if (!/^[\w-]{11}$/.test(id ?? "")) throw new Error("Cannot find a video ID in the URL.");
  return id;
}

/** The URL given on the command line, or the one `record` stored in the study folder. */
export function sourceUrl(folder, url) {
  const file = join(folder, "source.json");
  if (url) {
    mkdirSync(folder, { recursive: true });
    if (!existsSync(file)) appendFileSync(file, `${JSON.stringify({ url })}\n`);
    return url;
  }
  if (existsSync(file)) return JSON.parse(readFileSync(file, "utf8")).url;
  throw new Error(`Give the video URL, or run \`record\` into ${folder} first.`);
}

export const sleep = (ms, signal) =>
  new Promise((resolveSleep) => {
    if (signal?.aborted) return resolveSleep();
    const timer = setTimeout(resolveSleep, ms);
    signal?.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        resolveSleep();
      },
      { once: true },
    );
  });

/** An AbortSignal that fires on Ctrl+C, so captures stop and keep what they saved. */
export function interrupt() {
  const controller = new AbortController();
  process.once("SIGINT", () => {
    console.log("Stopping. Press Ctrl+C again to quit at once.");
    controller.abort();
    process.once("SIGINT", () => process.exit(130));
  });
  return controller.signal;
}
