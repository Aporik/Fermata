// Streams generated media for a set time, with scripted encoder outages.
//
// Video is a test pattern with the UTC wall clock, the stream clock, and a frame counter burned
// in. Audio never repeats except on purpose: a note that changes every second, picked by a hash of
// the second, beeps at the start of each minute whose count is the minute's last digit plus one
// and whose pitch rises every ten minutes, and the same six-second melody at 20 s in every 30 s,
// which stands in for a repeated song. Clocks and sound follow the stream clock, seconds since the stream started, so the
// media after an outage resumes where wall time is, and the outage is missing from it.

import { spawn } from "node:child_process";
import { bundled, killTree, sleep } from "./common.mjs";
import { FlvReader, publish } from "./rtmp.mjs";

const RATE = 30;

/** The note sequence, minute beeps, and melody, at stream second `O + t`. */
function toneExpression(offset) {
  const T = `(t+${offset})`;
  const second = `floor(${T})`;
  const minute = `floor(${T}/60)`;
  const inMinute = `(${T}-60*${minute})`;
  const inHalf = `mod(${T},30)`;
  const pitch = `(1000+100*floor(${minute}/10))`;
  const beeps = `0.5*lt(mod(${inMinute},0.5),0.25)*sin(2*PI*${pitch}*${T})`;
  const note = `floor((${inHalf}-20)*2)`;
  const melody = `0.5*sin(2*PI*440*pow(2,(mod(${note}*5,12)-5)/12)*${T})*sin(PI*mod(${inHalf}*2,1))`;
  const frequency = `220*pow(2,floor(25*mod(abs(sin(${second}*12.9898))*43758.5453,1))/12)`;
  const sequence = `0.4*sin(PI*(${T}-${second}))*(sin(2*PI*${frequency}*${T})+0.5*sin(3*PI*${frequency}*${T}))`;
  return `if(lt(${inMinute},0.5*(mod(${minute},10)+1)),${beeps},if(between(${inHalf},20,25.999),${melody},${sequence}))`;
}

function fontOption() {
  if (process.platform === "win32") return "fontfile='C\\:/Windows/Fonts/consola.ttf'";
  return "font=monospace";
}

/** ffmpeg arguments that write `seconds` of generated media from stream second `offset`. */
function generatorArgs({ offset, seconds, size = "1280x720", output }) {
  const font = fontOption();
  const box = "fontcolor=white:fontsize=h/14:box=1:boxcolor=black@0.6:boxborderw=8";
  const text = [
    `drawtext=${font}:${box}:x=24:y=24:text='UTC %{gmtime\\:%X}'`,
    `drawtext=${font}:${box}:x=24:y=24+th*1.6:text='stream %{pts\\:hms\\:${offset}}'`,
    `drawtext=${font}:${box}:x=24:y=24+th*3.2:text='frame %{eif\\:n+${Math.round(offset * RATE)}\\:d\\:7}'`,
  ].join(",");
  const tone = toneExpression(offset);
  return [
    "-hide_banner",
    "-nostdin",
    "-loglevel",
    "error",
    "-re",
    "-f",
    "lavfi",
    "-i",
    `testsrc2=size=${size}:rate=${RATE},${text}`,
    "-re",
    "-f",
    "lavfi",
    "-i",
    `aevalsrc='${tone}|${tone}':sample_rate=48000`,
    "-t",
    String(seconds),
    "-c:v",
    "libopenh264",
    "-b:v",
    size === "1280x720" ? "3000k" : "1000k",
    "-g",
    String(RATE * 2),
    "-pix_fmt",
    "yuv420p",
    "-c:a",
    "aac",
    "-b:a",
    "128k",
    "-ar",
    "48000",
    "-ac",
    "2",
    ...output,
  ];
}

/** `"240:60,400:30"` as outages that start at the first number and last the second, in seconds. */
export function parseOutages(text, duration) {
  if (!text) return [];
  const outages = text.split(",").map((part) => {
    const [at, length] = part.split(":").map(Number);
    if (!(at > 0 && length > 0)) throw new Error(`An outage is <at>:<seconds>, not ${part}`);
    return { at, length };
  });
  outages.sort((a, b) => a.at - b.at);
  let end = 0;
  for (const outage of outages) {
    if (outage.at < end || outage.at + outage.length >= duration) {
      throw new Error("Outages must not overlap and must end before the stream does.");
    }
    end = outage.at + outage.length;
  }
  return outages;
}

/** The stretches of stream time that carry media: `[from, to)` around each outage. */
export function sessions(duration, outages) {
  const result = [];
  let from = 0;
  for (const outage of outages) {
    result.push({ from, to: outage.at });
    from = outage.at + outage.length;
  }
  result.push({ from, to: duration });
  return result;
}

/**
 * Streams to `server` with `key`. In `disconnect` mode each outage closes the connection, as an
 * encoder that stops does. In `stall` mode the connection stays open and only the media stops.
 */
export async function stream({
  server,
  key,
  duration,
  outages,
  mode = "disconnect",
  size,
  log,
  signal,
}) {
  const plan = sessions(duration, outages);
  log("stream_plan", { duration, outages, mode, size });
  const started = Date.now();
  const elapsed = () => (Date.now() - started) / 1000;
  let connection;
  try {
    for (const [index, session] of plan.entries()) {
      await sleep(Math.max(0, session.from - elapsed()) * 1000, signal);
      while (!signal?.aborted && elapsed() < session.to - 0.5) {
        connection ??= await connect(server, key, log, signal);
        if (!connection) break;
        const offset = Math.max(session.from, elapsed());
        if (offset >= session.to - 0.5) {
          if (mode === "disconnect") await connection.close().catch(() => {});
          if (mode === "disconnect") connection = undefined;
          break;
        }
        const shift = mode === "stall" ? Math.round(offset * 1000) : 0;
        log("session_start", { session: index, stream_second: round(offset), wall: elapsed() });
        const result = await encode({
          offset,
          seconds: session.to - offset,
          size,
          connection,
          shift,
          signal,
        });
        log("session_end", { session: index, stream_second: round(elapsed()), ...result });
        if (result.failed || mode === "disconnect") {
          await connection.close().catch(() => {});
          connection = undefined;
        }
        if (result.failed && !signal?.aborted) await sleep(2000, signal);
      }
    }
  } finally {
    await connection?.close().catch(() => {});
  }
  log("stream_end", { seconds: round(elapsed()) });
}

async function connect(server, key, log, signal) {
  for (let attempt = 1; !signal?.aborted; attempt++) {
    try {
      return await publish(server, key, { log });
    } catch (error) {
      log("rtmp_error", { attempt, error: error.message });
      await sleep(Math.min(30, attempt * 5) * 1000, signal);
    }
  }
  return undefined;
}

/** Runs one ffmpeg and sends what it writes. */
async function encode({ offset, seconds, size, connection, shift, signal }) {
  const args = generatorArgs({
    offset: round(offset),
    seconds: round(seconds),
    size,
    output: ["-f", "flv", "-flvflags", "no_duration_filesize", "pipe:1"],
  });
  const ffmpeg = spawn(bundled("ffmpeg"), args, {
    stdio: ["ignore", "pipe", "pipe"],
    detached: process.platform !== "win32",
    windowsHide: true,
  });
  const errors = [];
  ffmpeg.stderr.on("data", (chunk) => errors.push(chunk));
  const stop = () => killTree(ffmpeg.pid);
  signal?.addEventListener("abort", stop, { once: true });
  const exited = new Promise((resolveExit) => ffmpeg.on("close", resolveExit));
  const reader = new FlvReader();
  let tags = 0;
  let failed;
  try {
    for await (const chunk of ffmpeg.stdout) {
      for (const tag of reader.push(chunk)) {
        await connection.send(tag, shift);
        tags++;
      }
    }
  } catch (error) {
    failed = error.message;
    stop();
  } finally {
    signal?.removeEventListener("abort", stop);
  }
  const code = await exited;
  const stderr = Buffer.concat(errors).toString("utf8").trim().split("\n").slice(-3).join(" | ");
  return { tags, exit: code, ...(failed ? { failed } : {}), ...(stderr ? { ffmpeg: stderr } : {}) };
}

const round = (value) => Math.round(value * 1000) / 1000;
