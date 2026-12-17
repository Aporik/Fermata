// The live capture study of R3 phase P17. See README.md beside this file.

import { join } from "node:path";
import { parseArgs } from "node:util";
import { analyze } from "./analyze.mjs";
import { postlive, record, vod } from "./capture.mjs";
import { interrupt, jsonLog, readSecret, sourceUrl } from "./common.mjs";
import { selftest } from "./selftest.mjs";
import { parseOutages, stream } from "./stream.mjs";

const [command, ...rest] = process.argv.slice(2);
const options = {
  stream: {
    "key-file": { type: "string" },
    server: { type: "string", default: "rtmps://a.rtmps.youtube.com:443/live2" },
    duration: { type: "string", default: "600" },
    outage: { type: "string" },
    mode: { type: "string", default: "disconnect" },
    size: { type: "string", default: "1280x720" },
  },
  record: {
    cookies: { type: "string" },
    "start-index": { type: "string", default: "0" },
    idle: { type: "string", default: "120" },
    grace: { type: "string", default: "120" },
    wait: { type: "string", default: "15" },
    manifest: { type: "string" },
  },
  postlive: {
    cookies: { type: "string" },
    every: { type: "string", default: "30" },
    wait: { type: "string", default: "120" },
    manifest: { type: "string" },
  },
  vod: {
    cookies: { type: "string" },
    name: { type: "string", default: "vod" },
    every: { type: "string" },
    now: { type: "boolean", default: false },
    days: { type: "string", default: "7" },
  },
  analyze: {
    out: { type: "string" },
    "no-compare": { type: "boolean", default: false },
  },
  selftest: {
    keep: { type: "string" },
  },
};

if (!options[command]) {
  console.error(
    "usage: main.mjs <stream|record|postlive|vod|analyze|selftest> ... (see tools/live-study/README.md)",
  );
  process.exit(2);
}
const { values, positionals } = parseArgs({
  args: rest,
  options: options[command],
  allowPositionals: true,
});
const number = (name) => {
  const value = Number(values[name]);
  if (!Number.isFinite(value) || value < 0) throw new Error(`--${name} must be a number`);
  return value;
};
const signal = interrupt();
const [folder, url] = positionals;

switch (command) {
  case "stream": {
    if (!values["key-file"])
      throw new Error("Give the stream key with --key-file <path>, or --key-file - for stdin.");
    if (!["disconnect", "stall"].includes(values.mode))
      throw new Error("--mode is disconnect or stall");
    const key = await readSecret(values["key-file"]);
    const duration = number("duration");
    const log = jsonLog(join(folder ?? ".", "stream.jsonl"), { secrets: [key] });
    await stream({
      server: values.server,
      key,
      duration,
      outages: parseOutages(values.outage, duration),
      mode: values.mode,
      size: values.size,
      log,
      signal,
    });
    break;
  }
  case "record":
    if (!folder) throw new Error("usage: record <folder> <url>");
    await record({
      folder,
      url: values.manifest ? undefined : sourceUrl(folder, url),
      cookies: values.cookies,
      manifest: values.manifest,
      startIndex: number("start-index"),
      idle: number("idle"),
      grace: number("grace"),
      wait: number("wait"),
      signal,
    });
    break;
  case "postlive":
    if (!folder) throw new Error("usage: postlive <folder> [url]");
    await postlive({
      folder,
      url: values.manifest ? undefined : sourceUrl(folder, url),
      cookies: values.cookies,
      manifest: values.manifest,
      every: number("every"),
      wait: number("wait"),
      signal,
    });
    break;
  case "vod":
    if (!folder) throw new Error("usage: vod <folder> [url]");
    await vod({
      folder,
      url: sourceUrl(folder, url),
      cookies: values.cookies,
      name: values.name,
      every: values.every ? number("every") : undefined,
      now: values.now,
      days: number("days"),
      signal,
    });
    break;
  case "analyze":
    if (positionals.length === 0) throw new Error("usage: analyze <folder>... [--out summary.md]");
    await analyze(positionals, { out: values.out, compare: !values["no-compare"] });
    break;
  case "selftest":
    await selftest({ keep: values.keep, signal });
    break;
}
