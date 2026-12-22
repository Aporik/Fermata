import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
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

/**
 * Records which checkout a build home belongs to, so `sweep` can tell when its owner is gone.
 * Every development command calls it before it writes anything into the home.
 */
export function claimHome(canonical, env = process.env) {
  const { home } = checkoutHome(canonical, env);
  const owner = join(home, "owner");
  if (existsSync(owner) && readFileSync(owner, "utf8") === canonical) return;
  mkdirSync(home, { recursive: true });
  // A torn write would name another checkout.
  const temporary = `${owner}.${process.pid}`;
  writeFileSync(temporary, canonical);
  try {
    renameSync(temporary, owner);
  } catch (error) {
    // Windows refuses the rename while another command of this checkout claims the home.
    rmSync(temporary, { force: true });
    if (readFileSync(owner, "utf8") !== canonical) throw error;
  }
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
