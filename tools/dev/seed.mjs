import { execFileSync, spawnSync } from "node:child_process";
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readdirSync,
  readSync,
  realpathSync,
  renameSync,
  rmSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { checkoutHome } from "./checkout.mjs";

/**
 * Starts a linked worktree's first debug build from the main checkout's compiled dependencies. On a
 * Dev Drive the copy shares its blocks, so it takes about a second. It leaves out Fermata's own
 * crates: Cargo compares only their timestamps, so it would accept the main checkout's code as this
 * worktree's. Without a usable source, Cargo builds everything.
 */
export function seedBuild(root, target, env = process.env) {
  if (process.platform !== "win32") return;
  // A seed that was killed leaves its copy, which never becomes `debug`.
  for (const name of existsSync(target) ? readdirSync(target) : []) {
    const pid = /^seed-(\d+)$/.exec(name)?.[1];
    if (pid && !alive(Number(pid))) remove(join(target, name));
  }
  const debug = join(target, "debug");
  if (existsSync(debug)) return;
  const partial = join(target, `seed-${process.pid}`);
  try {
    const main = dirname(
      execFileSync("git", ["rev-parse", "--path-format=absolute", "--git-common-dir"], {
        cwd: root,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }).trim(),
    );
    const source = join(checkoutHome(realpathSync.native(main), env).home, basename(target));
    if (source === target || !existsSync(join(source, "debug", "build"))) return;
    if (building(source)) return;
    mkdirSync(target, { recursive: true });
    const { status } = spawnSync(
      "robocopy",
      [join(source, "debug", "build"), join(partial, "build")]
        .concat("/E /MT:16 /COPY:DAT /DCOPY:T /R:0 /XD".split(" "))
        .concat(workspaceCrates(root)),
      { stdio: "ignore" },
    );
    // Robocopy reports success below 8. A build that began meanwhile may have left partial units.
    if (status === null || status >= 8 || building(source)) return;
    renameSync(partial, debug);
  } catch (error) {
    // Another command here may have started its build first. Cargo works without a seed either way.
    if (!existsSync(debug)) console.warn(`Building without a seed. ${error.message}`);
  } finally {
    remove(partial);
  }
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code !== "ESRCH";
  }
}

/** A scanner can hold a copied file for a moment. The next command removes what stays. */
function remove(path) {
  try {
    rmSync(path, { recursive: true, force: true, maxRetries: 3 });
  } catch {}
}

/** Cargo holds this lock for a whole build, and Windows then refuses to read the file. */
function building(target) {
  const file = openSync(join(target, "debug", ".cargo-build-lock"), "r");
  try {
    readSync(file, Buffer.alloc(1));
    return false;
  } catch (error) {
    if (error.code === "EBUSY") return true;
    throw error;
  } finally {
    closeSync(file);
  }
}

function workspaceCrates(root) {
  const metadata = execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  });
  return JSON.parse(metadata).packages.map(({ name }) => name);
}
