import { createHash } from "node:crypto";
import { homedir } from "node:os";
import { join, relative } from "node:path";

/** The folder that every checkout's builds and development data live in. */
export function devCache(env = process.env) {
  const cache =
    env.FERMATA_DEV_HOME || env.LOCALAPPDATA || env.XDG_CACHE_HOME || join(homedir(), ".cache");
  return join(cache, "fm");
}

export function checkoutHome(canonical, env = process.env) {
  const key = createHash("sha256")
    .update(process.platform === "win32" ? canonical.toLowerCase() : canonical)
    .digest("hex")
    .slice(0, 12);
  return { key, home: join(devCache(env), key) };
}

export function checkout(canonical, env = process.env) {
  const { key, home } = checkoutHome(canonical, env);
  const target = join(home, "t");
  for (const name of ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"]) {
    if (env[name] && relative(target, env[name])) {
      throw new Error(`${name} points outside this checkout's target. Unset it to use ${target}`);
    }
  }
  return {
    port: 16000 + (Number.parseInt(key, 16) % 30000),
    coreTarget: join(home, "core"),
    CARGO_TARGET_DIR: target,
    FERMATA_WORKSPACE: join(home, "workspace"),
    FERMATA_ARCHIVE: join(home, "archive"),
    WEBVIEW2_USER_DATA_FOLDER: join(home, "webview"),
  };
}
