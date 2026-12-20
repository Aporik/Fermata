// The programs that the app bundles beside its executable, pinned by version and SHA-256.
//
// `fetchSidecars` downloads each archive once into a cache that every checkout shares. It extracts
// the programs under their plain names into `toolsFolder()`, where tests and checks run them, and
// copies them into `src-tauri/binaries/` under the names that Tauri's `externalBin` expects. The
// DLLs that `ffmpeg` and `ffprobe` share keep their names in both folders, and `bundle.resources`
// installs them beside the programs. So do the Visual C++ runtime DLLs, which also serve the ONNX
// Runtime that Fermata.exe loads, because Windows looks for a DLL's imports beside the executable.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { copyFile, link, mkdir, mkdtemp, readdir, rename, rm, stat } from "node:fs/promises";
import { join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { llama } from "./llama.mjs";
import { devCache } from "./checkout.mjs";
import { vcRuntime } from "./vcruntime.mjs";

const github = "https://github.com";
export const denoVersion = "2.9.9";
// BtbN keeps the last build of each month.
export const ffmpegBuild = {
  release: "autobuild-2026-11-30-12-45",
  name: "ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1",
};
const ffmpeg = ffmpegBuild.name;
const ffmpegLibraries = [
  "avcodec-62",
  "avdevice-62",
  "avfilter-11",
  "avformat-62",
  "avutil-60",
  "swresample-6",
  "swscale-9",
];

/**
 * Each download, the programs inside it, and the DLLs they load. `null` means the download is the
 * program.
 */
const pins = {
  "x86_64-pc-windows-msvc": [
    llama,
    vcRuntime,
    {
      url: `${github}/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp.exe`,
      sha256: "4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6",
      programs: { "yt-dlp": null },
    },
    {
      url: `${github}/denoland/deno/releases/download/v${denoVersion}/deno-x86_64-pc-windows-msvc.zip`,
      sha256: "efdeb5d780faba02b4af2dddaaae6b360c188f97f0e43774df56e0240b7aeade",
      programs: { deno: "deno.exe" },
    },
    {
      url: `${github}/BtbN/FFmpeg-Builds/releases/download/${ffmpegBuild.release}/${ffmpeg}.zip`,
      sha256: "ee25bbe9f737686b2184ff119cada3f3db3371e73d9a5839c63feaee84537d4e",
      programs: { ffmpeg: `${ffmpeg}/bin/ffmpeg.exe`, ffprobe: `${ffmpeg}/bin/ffprobe.exe` },
      libraries: ffmpegLibraries.map((name) => `${ffmpeg}/bin/${name}.dll`),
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

/** Whether this host has pinned sidecars at all. */
export function hasSidecars() {
  return Boolean(pins[host()]);
}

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
    const missing = [];
    for (const file of files(download, triple)) {
      const path = join(tools, file.name);
      const hash = expectedHash(download, file);
      if (!(await exists(path)) || (hash && (await sha256(path)) !== hash)) missing.push(file);
    }
    if (missing.length) {
      const archive = join(cache, `${download.sha256}-${download.url.split("/").pop()}`);
      if (!(await exists(archive)) || (await sha256(archive)) !== download.sha256) {
        await fetchVerified(download, archive);
      }
      await extract(archive, missing, tools, download);
    }
  }
  const binaries = join(root, "src-tauri", "binaries");
  await mkdir(binaries, { recursive: true });
  const placed = new Set();
  for (const download of downloads) {
    for (const file of files(download, triple)) {
      if (!file.bundled) continue;
      await place(join(tools, file.name), join(binaries, file.bundled));
      placed.add(file.bundled);
    }
  }
  // The installer takes every DLL here, so a library from an earlier pin must not stay behind.
  for (const name of await readdir(binaries)) {
    if (!placed.has(name)) await rm(join(binaries, name), { force: true });
  }
}

/**
 * Each file of a download: its `entry` in the archive (`null` for the download itself), its `name`
 * in the tools folder, and its name in `src-tauri/binaries/`.
 */
function files(download, triple) {
  const programs = Object.entries(download.programs).map(([name, entry]) => ({
    entry,
    name: name + extension,
    bundled: `${name}-${triple}${extension}`,
  }));
  const libraries = (download.libraries ?? []).map((entry) => {
    const name = entry.split("/").pop();
    return { entry, name, bundled: name };
  });
  const notices = (download.notices ?? []).map((entry) => ({ entry, name: entry }));
  return [...programs, ...libraries, ...notices];
}

/** A download that pins file hashes must pin every file Fermata takes from it. */
function expectedHash(download, { entry, name }) {
  if (!download.hashes) return undefined;
  const hash = download.hashes[entry];
  if (!hash) throw new Error(`No pinned SHA-256 for ${name}`);
  return hash;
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

/** Writes each file under its tools-folder name, through a temporary folder beside the tools. */
async function extract(archive, files, tools, download) {
  const scratch = await mkdtemp(join(tools, "..", ".extract-"));
  try {
    const entries = files.flatMap(({ entry }) => (entry ? [entry] : []));
    if (entries.length) {
      // Windows' own bsdtar reads zip files. Git's GNU tar earlier in PATH does not.
      const tar = process.env.SystemRoot
        ? join(process.env.SystemRoot, "System32", "tar.exe")
        : "tar";
      execFileSync(tar, ["-xf", archive, "-C", scratch, ...entries], { stdio: "inherit" });
    }
    for (const { entry, name } of files) {
      const staged = join(scratch, name + ".new");
      await copyFile(entry ? join(scratch, entry) : archive, staged);
      const hash = expectedHash(download, { entry, name });
      if (hash && (await sha256(staged)) !== hash)
        throw new Error(`Unexpected SHA-256 for ${name}`);
      await rename(staged, join(tools, name));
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
