// The programs that the app bundles beside its executable, pinned by version and SHA-256.
//
// `fetchSidecars` downloads each archive once into a cache that every checkout shares. It extracts
// the programs under their plain names into `toolsFolder()`, where tests and checks run them, and
// copies them into `src-tauri/binaries/` under the names that Tauri's `externalBin` expects.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { copyFile, link, mkdir, mkdtemp, rename, rm, stat } from "node:fs/promises";
import { join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { devCache } from "./checkout.mjs";

const github = "https://github.com";
const ffmpeg = "ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-8.1";

/** Each download and the programs inside it. `null` means the download is the program. */
const pins = {
  "x86_64-pc-windows-msvc": [
    {
      url: `${github}/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp.exe`,
      sha256: "4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6",
      programs: { "yt-dlp": null },
    },
    {
      url: `${github}/denoland/deno/releases/download/v2.9.9/deno-x86_64-pc-windows-msvc.zip`,
      sha256: "efdeb5d780faba02b4af2dddaaae6b360c188f97f0e43774df56e0240b7aeade",
      programs: { deno: "deno.exe" },
    },
    {
      // BtbN keeps the last build of each month.
      url: `${github}/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/${ffmpeg}.zip`,
      sha256: "a38f0e8a61686838186ac51e7b81afe3e23a5950b5e9346b38114689da8e02bc",
      programs: { ffmpeg: `${ffmpeg}/bin/ffmpeg.exe`, ffprobe: `${ffmpeg}/bin/ffprobe.exe` },
    },
  ],
};

function host() {
  const arch = { x64: "x86_64", arm64: "aarch64" }[process.arch];
  const os = { win32: "pc-windows-msvc", darwin: "apple-darwin", linux: "unknown-linux-gnu" }[
    process.platform
  ];
  return `${arch}-${os}`;
}

const extension = process.platform === "win32" ? ".exe" : "";

/** Where the plain-named programs for this host live. Changes whenever a pin changes. */
export function toolsFolder(env = process.env) {
  const triple = host();
  const key = createHash("sha256")
    .update(JSON.stringify(pins[triple] ?? []))
    .digest("hex")
    .slice(0, 12);
  return join(devCache(env), "sidecars", `${triple}-${key}`);
}

export async function fetchSidecars(root, env = process.env) {
  const triple = host();
  const downloads = pins[triple];
  if (!downloads) {
    console.warn(`No sidecars are pinned for ${triple}. Saving and importing will not work.`);
    return;
  }
  const tools = toolsFolder(env);
  const cache = join(devCache(env), "sidecars", "downloads");
  await mkdir(cache, { recursive: true });
  await mkdir(tools, { recursive: true });
  for (const download of downloads) {
    const names = Object.keys(download.programs);
    const missing = [];
    for (const name of names) {
      if (!(await exists(join(tools, name + extension)))) missing.push(name);
    }
    if (missing.length) {
      const file = join(cache, `${download.sha256}-${download.url.split("/").pop()}`);
      if (!(await exists(file)) || (await sha256(file)) !== download.sha256) {
        await fetchVerified(download, file);
      }
      await extract(download, file, missing, tools);
    }
  }
  const binaries = join(root, "src-tauri", "binaries");
  await mkdir(binaries, { recursive: true });
  for (const download of downloads) {
    for (const name of Object.keys(download.programs)) {
      const target = join(binaries, `${name}-${triple}${extension}`);
      await place(join(tools, name + extension), target);
    }
  }
}

async function fetchVerified({ url, sha256: expected }, file) {
  console.log(`Downloading ${url}`);
  const response = await fetch(url);
  if (!response.ok || !response.body) throw new Error(`${url}: HTTP ${response.status}`);
  const partial = `${file}.part`;
  const hash = createHash("sha256");
  const body = Readable.fromWeb(response.body);
  body.on("data", (chunk) => hash.update(chunk));
  await pipeline(body, createWriteStream(partial));
  const actual = hash.digest("hex");
  if (actual !== expected) {
    await rm(partial, { force: true });
    throw new Error(`${url} has SHA-256 ${actual}, not the pinned ${expected}`);
  }
  await rename(partial, file);
}

/** Writes each program under its plain name, through a temporary folder beside the tools. */
async function extract(download, file, names, tools) {
  const scratch = await mkdtemp(join(tools, "..", ".extract-"));
  try {
    for (const name of names) {
      const entry = download.programs[name];
      let source = file;
      if (entry) {
        // Windows' own bsdtar reads zip files. Git's GNU tar earlier in PATH does not.
        const tar = process.env.SystemRoot
          ? join(process.env.SystemRoot, "System32", "tar.exe")
          : "tar";
        execFileSync(tar, ["-xf", file, "-C", scratch, entry], { stdio: "inherit" });
        source = join(scratch, entry);
      }
      const staged = join(scratch, name + extension + ".new");
      await copyFile(source, staged);
      await rename(staged, join(tools, name + extension));
    }
  } finally {
    await rm(scratch, { recursive: true, force: true });
  }
}

/** Links the target to the cached program, or copies it across volumes. Skips an identical file. */
async function place(source, target) {
  const [from, to] = await Promise.all([stat(source), stat(target).catch(() => undefined)]);
  if (to && to.size === from.size && (to.ino === from.ino || (await same(source, target)))) return;
  await rm(target, { force: true });
  try {
    await link(source, target);
  } catch {
    await copyFile(source, target);
  }
}

async function same(a, b) {
  const [first, second] = await Promise.all([sha256(a), sha256(b)]);
  return first === second;
}

async function sha256(file) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest("hex");
}

async function exists(file) {
  return stat(file).then(
    () => true,
    () => false,
  );
}
