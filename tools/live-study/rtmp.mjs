// A minimal RTMP and RTMPS publisher. ffmpeg cannot read a stream key from a file or stdin, and
// its command line is visible to every process of the user, so ffmpeg writes FLV to a pipe and
// this module sends it with the key held only in memory.

import { randomBytes } from "node:crypto";
import net from "node:net";
import tls from "node:tls";

// AMF0 values: numbers, booleans, strings, null, objects, ECMA and strict arrays.

export function amfEncode(values) {
  return Buffer.concat(values.map(encodeValue));
}

function encodeValue(value) {
  if (value === null) return Buffer.from([5]);
  if (value === undefined) return Buffer.from([6]);
  if (typeof value === "number") {
    const buffer = Buffer.alloc(9);
    buffer.writeDoubleBE(value, 1);
    return buffer;
  }
  if (typeof value === "boolean") return Buffer.from([1, value ? 1 : 0]);
  if (typeof value === "string") return Buffer.concat([Buffer.from([2]), shortString(value)]);
  const parts = [Buffer.from([3])];
  for (const [key, item] of Object.entries(value)) parts.push(shortString(key), encodeValue(item));
  parts.push(Buffer.from([0, 0, 9]));
  return Buffer.concat(parts);
}

function shortString(text) {
  const data = Buffer.from(text, "utf8");
  const length = Buffer.alloc(2);
  length.writeUInt16BE(data.length);
  return Buffer.concat([length, data]);
}

export function amfDecode(buffer) {
  const values = [];
  let offset = 0;
  while (offset < buffer.length) {
    const [value, next] = decodeValue(buffer, offset);
    values.push(value);
    offset = next;
  }
  return values;
}

function decodeValue(buffer, start) {
  let offset = start + 1;
  switch (buffer[start]) {
    case 0:
      return [buffer.readDoubleBE(offset), offset + 8];
    case 1:
      return [buffer[offset] !== 0, offset + 1];
    case 2: {
      const length = buffer.readUInt16BE(offset);
      return [buffer.toString("utf8", offset + 2, offset + 2 + length), offset + 2 + length];
    }
    case 3:
      return decodeProperties(buffer, offset);
    case 5:
      return [null, offset];
    case 6:
      return [undefined, offset];
    case 8:
      return decodeProperties(buffer, offset + 4);
    case 10: {
      const count = buffer.readUInt32BE(offset);
      offset += 4;
      const items = [];
      for (let index = 0; index < count; index++) {
        const [item, next] = decodeValue(buffer, offset);
        items.push(item);
        offset = next;
      }
      return [items, offset];
    }
    case 12: {
      const length = buffer.readUInt32BE(offset);
      return [buffer.toString("utf8", offset + 4, offset + 4 + length), offset + 4 + length];
    }
    default:
      throw new Error(`Unsupported AMF0 type ${buffer[start]}`);
  }
}

function decodeProperties(buffer, start) {
  const object = {};
  let offset = start;
  for (;;) {
    const length = buffer.readUInt16BE(offset);
    if (length === 0 && buffer[offset + 2] === 9) return [object, offset + 3];
    const key = buffer.toString("utf8", offset + 2, offset + 2 + length);
    const [value, next] = decodeValue(buffer, offset + 2 + length);
    object[key] = value;
    offset = next;
  }
}

/** Reads FLV tags from chunks of a stream: `{type, timestamp, data}`, skipping the header. */
export class FlvReader {
  #pending = Buffer.alloc(0);
  #header = false;

  push(chunk) {
    this.#pending = Buffer.concat([this.#pending, chunk]);
    const tags = [];
    if (!this.#header) {
      if (this.#pending.length < 13) return tags;
      if (this.#pending.toString("latin1", 0, 3) !== "FLV") throw new Error("Not an FLV stream");
      this.#pending = this.#pending.subarray(this.#pending.readUInt32BE(5) + 4);
      this.#header = true;
    }
    while (this.#pending.length >= 11) {
      const size = this.#pending.readUIntBE(1, 3);
      if (this.#pending.length < 11 + size + 4) break;
      const timestamp = this.#pending.readUIntBE(4, 3) | (this.#pending[7] << 24);
      tags.push({
        type: this.#pending[0] & 0x1f,
        timestamp: timestamp >>> 0,
        data: this.#pending.subarray(11, 11 + size),
      });
      this.#pending = this.#pending.subarray(11 + size + 4);
    }
    return tags;
  }
}

const CHUNK_SIZE = 4096;
const SET_CHUNK_SIZE = 1;
const ACKNOWLEDGEMENT = 3;
const USER_CONTROL = 4;
const WINDOW_ACK_SIZE = 5;
const AUDIO = 8;
const VIDEO = 9;
const DATA = 18;
const COMMAND = 20;

/** One message as chunks with a full header first. */
export function chunkMessage({ csid, timestamp, type, streamId, payload }, chunkSize) {
  const time = timestamp >>> 0;
  const extended = time >= 0xffffff;
  const extra = extended ? 4 : 0;
  const header = Buffer.alloc(12 + extra);
  header[0] = csid;
  header.writeUIntBE(extended ? 0xffffff : time, 1, 3);
  header.writeUIntBE(payload.length, 4, 3);
  header[7] = type;
  header.writeUInt32LE(streamId, 8);
  if (extended) header.writeUInt32BE(time, 12);
  const parts = [header];
  for (let offset = 0; offset < payload.length; offset += chunkSize) {
    if (offset > 0) {
      const continuation = Buffer.alloc(1 + extra);
      continuation[0] = 0xc0 | csid;
      if (extended) continuation.writeUInt32BE(time, 1);
      parts.push(continuation);
    }
    parts.push(payload.subarray(offset, offset + chunkSize));
  }
  return Buffer.concat(parts);
}

/** Reassembles messages from the server's chunk stream. */
export class ChunkReader {
  chunkSize = 128;
  #pending = Buffer.alloc(0);
  #streams = new Map();

  push(chunk) {
    this.#pending = Buffer.concat([this.#pending, chunk]);
    const messages = [];
    for (;;) {
      const message = this.#next();
      if (message === undefined) return messages;
      if (message) messages.push(message);
    }
  }

  /** The next whole message, `null` after a partial chunk, or `undefined` without enough data. */
  #next() {
    const buffer = this.#pending;
    if (buffer.length < 1) return undefined;
    const format = buffer[0] >> 6;
    let csid = buffer[0] & 0x3f;
    let offset = 1;
    if (csid === 0) {
      if (buffer.length < 2) return undefined;
      csid = 64 + buffer[1];
      offset = 2;
    } else if (csid === 1) {
      if (buffer.length < 3) return undefined;
      csid = 64 + buffer[1] + buffer[2] * 256;
      offset = 3;
    }
    const headerLength = [11, 7, 3, 0][format];
    if (buffer.length < offset + headerLength) return undefined;
    const previous = this.#streams.get(csid) ?? {
      timestamp: 0,
      delta: 0,
      length: 0,
      type: 0,
      streamId: 0,
      parts: [],
      received: 0,
      extended: false,
    };
    const state = { ...previous };
    let time = 0;
    if (format <= 2) time = buffer.readUIntBE(offset, 3);
    if (format <= 1) {
      state.length = buffer.readUIntBE(offset + 3, 3);
      state.type = buffer[offset + 6];
    }
    if (format === 0) state.streamId = buffer.readUInt32LE(offset + 7);
    offset += headerLength;
    const extended = format <= 2 ? time === 0xffffff : previous.extended;
    if (extended) {
      if (buffer.length < offset + 4) return undefined;
      if (format <= 2) time = buffer.readUInt32BE(offset);
      offset += 4;
    }
    state.extended = extended;
    const starting = previous.received === 0;
    if (starting) {
      if (format === 0) state.timestamp = time;
      else if (format === 3) state.timestamp = previous.timestamp + previous.delta;
      else {
        state.delta = time;
        state.timestamp = previous.timestamp + time;
      }
      state.parts = [];
    }
    const take = Math.min(this.chunkSize, state.length - state.received);
    if (buffer.length < offset + take) return undefined;
    state.parts = [...state.parts, buffer.subarray(offset, offset + take)];
    state.received += take;
    this.#pending = buffer.subarray(offset + take);
    if (state.received < state.length) {
      this.#streams.set(csid, state);
      return null;
    }
    const payload = Buffer.concat(state.parts);
    this.#streams.set(csid, { ...state, parts: [], received: 0 });
    if (state.type === SET_CHUNK_SIZE) this.chunkSize = payload.readUInt32BE(0) & 0x7fffffff;
    return { type: state.type, streamId: state.streamId, timestamp: state.timestamp, payload };
  }
}

/**
 * Connects to `server`, such as `rtmps://a.rtmps.youtube.com:443/live2`, and publishes `key`.
 * Returns `send(tag)` for FLV tags and `close()`. Every error message has the key removed.
 */
export async function publish(server, key, { log = () => {} } = {}) {
  const url = new URL(server);
  const secure = url.protocol === "rtmps:";
  if (!secure && url.protocol !== "rtmp:")
    throw new Error("The server must be rtmp:// or rtmps://");
  const port = Number(url.port) || (secure ? 443 : 1935);
  const app = url.pathname.replace(/^\/+|\/+$/g, "");
  const tcUrl = `${url.protocol}//${url.hostname}:${port}/${app}`;
  const scrub = (text) => String(text).split(key).join("<key>");

  const socket = await new Promise((resolveSocket, reject) => {
    const options = { host: url.hostname, port, servername: url.hostname };
    const connection = secure ? tls.connect(options) : net.connect(options);
    connection.once(secure ? "secureConnect" : "connect", () => resolveSocket(connection));
    connection.once("error", reject);
  });
  socket.setNoDelay(true);

  let received = 0;
  let acknowledged = 0;
  let window = 0;
  let failure;
  const waiters = [];
  const incoming = [];
  const reader = new ChunkReader();
  let handshake = Buffer.alloc(0);
  let handshaken = false;
  let settleHandshake;
  const handshakeDone = new Promise((resolveDone, reject) => {
    const timer = setTimeout(() => reject(new Error("No handshake in 15 seconds")), 15_000);
    settleHandshake = (s1, error) => {
      clearTimeout(timer);
      if (error) reject(error);
      else resolveDone(s1);
    };
  });
  handshakeDone.catch(() => {});

  const fail = (error) => {
    failure ??= new Error(scrub(error.message ?? error));
    for (const waiter of waiters.splice(0)) waiter.reject(failure);
    settleHandshake(undefined, failure);
  };
  socket.on("error", fail);
  socket.on("close", () => fail(new Error("The server closed the connection")));
  socket.on("data", (chunk) => {
    received += chunk.length;
    if (!handshaken) {
      handshake = Buffer.concat([handshake, chunk]);
      if (handshake.length < 1 + 1536 * 2) return;
      handshaken = true;
      settleHandshake(handshake.subarray(1, 1537));
      chunk = handshake.subarray(1 + 1536 * 2);
      if (chunk.length === 0) return;
    }
    try {
      for (const message of reader.push(chunk)) handle(message);
    } catch (error) {
      fail(error);
    }
    if (window > 0 && received - acknowledged >= window) {
      acknowledged = received;
      const payload = Buffer.alloc(4);
      payload.writeUInt32BE(received >>> 0);
      write({ csid: 2, timestamp: 0, type: ACKNOWLEDGEMENT, streamId: 0, payload });
    }
  });

  function handle(message) {
    if (message.type === WINDOW_ACK_SIZE) window = message.payload.readUInt32BE(0);
    if (message.type === USER_CONTROL && message.payload.readUInt16BE(0) === 6) {
      const payload = Buffer.alloc(6);
      payload.writeUInt16BE(7);
      message.payload.copy(payload, 2, 2, 6);
      write({ csid: 2, timestamp: 0, type: USER_CONTROL, streamId: 0, payload });
    }
    if (message.type !== COMMAND) return;
    const values = amfDecode(message.payload);
    incoming.push(values);
    for (const waiter of waiters.filter((item) => item.match(values))) {
      waiters.splice(waiters.indexOf(waiter), 1);
      waiter.resolve(values);
    }
  }

  function write(message) {
    if (failure) throw failure;
    return socket.write(chunkMessage(message, CHUNK_SIZE));
  }

  function expect(match, what) {
    const found = incoming.find(match);
    if (found) return Promise.resolve(found);
    if (failure) return Promise.reject(failure);
    return new Promise((resolveWait, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`No answer to ${what} in 15 seconds`)),
        15_000,
      );
      waiters.push({
        match,
        resolve: (values) => {
          clearTimeout(timer);
          resolveWait(values);
        },
        reject: (error) => {
          clearTimeout(timer);
          reject(error);
        },
      });
    });
  }

  const answer = (transaction, what) =>
    expect(
      (values) => ["_result", "_error"].includes(values[0]) && values[1] === transaction,
      what,
    ).then((values) => {
      if (values[0] === "_error") throw new Error(scrub(`${what} failed: ${describe(values[3])}`));
      return values;
    });

  try {
    const c1 = Buffer.concat([Buffer.alloc(8), randomBytes(1528)]);
    socket.write(Buffer.concat([Buffer.from([3]), c1]));
    socket.write(await handshakeDone);

    const size = Buffer.alloc(4);
    size.writeUInt32BE(CHUNK_SIZE);
    write({ csid: 2, timestamp: 0, type: SET_CHUNK_SIZE, streamId: 0, payload: size });
    const command = (values, streamId = 0, csid = 3) =>
      write({ csid, timestamp: 0, type: COMMAND, streamId, payload: amfEncode(values) });

    command([
      "connect",
      1,
      {
        app,
        type: "nonprivate",
        flashVer: "FMLE/3.0 (compatible; FMSc/1.0)",
        swfUrl: tcUrl,
        tcUrl,
      },
    ]);
    await answer(1, "connect");
    command(["releaseStream", 2, null, key]);
    command(["FCPublish", 3, null, key]);
    command(["createStream", 4, null]);
    const created = await answer(4, "createStream");
    const streamId = created[3];
    command(["publish", 5, null, key, "live"], streamId, 4);
    const status = await expect((values) => values[0] === "onStatus", "publish");
    const info = status[3] ?? {};
    if (info.level === "error" || info.code !== "NetStream.Publish.Start") {
      throw new Error(scrub(`publish failed: ${describe(info)}`));
    }
    log("rtmp_publishing", { server: `${url.protocol}//${url.hostname}:${port}/${app}` });

    return {
      /** Sends one FLV tag, shifted by `offset` milliseconds. Resolves once the socket drains. */
      async send(tag, offset = 0) {
        if (failure) throw failure;
        const timestamp = tag.timestamp + offset;
        let flushed;
        if (tag.type === DATA) {
          const payload = Buffer.concat([amfEncode(["@setDataFrame"]), tag.data]);
          flushed = write({ csid: 4, timestamp, type: DATA, streamId, payload });
        } else if (tag.type === AUDIO || tag.type === VIDEO) {
          const csid = tag.type === AUDIO ? 4 : 6;
          flushed = write({ csid, timestamp, type: tag.type, streamId, payload: tag.data });
        } else return;
        if (!flushed) {
          await new Promise((resolveDrain, reject) => {
            const onError = () => reject(failure);
            socket.once("drain", () => {
              socket.off("close", onError);
              resolveDrain();
            });
            socket.once("close", onError);
          });
        }
      },
      get failure() {
        return failure;
      },
      async close() {
        if (!failure) {
          try {
            command(["FCUnpublish", 6, null, key]);
            command(["deleteStream", 7, null, streamId]);
          } catch {
            // The connection already failed.
          }
        }
        await new Promise((resolveEnd) => socket.end(resolveEnd));
        socket.destroy();
      },
    };
  } catch (error) {
    socket.destroy();
    throw new Error(scrub(error.message));
  }
}

function describe(info) {
  if (!info || typeof info !== "object") return String(info);
  return [info.code, info.description].filter(Boolean).join(": ");
}
