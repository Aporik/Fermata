import { execFileSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  renameSync,
  rmdirSync,
  rmSync,
  statSync,
  unlinkSync,
} from "node:fs";
import { dirname, join, parse, relative, resolve } from "node:path";
import { checkoutHome, claimHome, devCache } from "./checkout.mjs";

/**
 * Removes what finished work leaves behind. A branch is finished when a merged PR's head is its
 * tip, so a squash merge counts and a commit made after the PR keeps the branch. A branch with
 * another name counts too when every commit it adds to main is part of a merged PR's head, which
 * covers a head pushed under a new name and the branches it absorbed. That PR must have merged into
 * main, because one that merged into another branch also contains its unfinished parent. A worktree
 * without a branch follows the second rule. Running it again changes nothing. Returns why it kept a
 * finished branch, a folder, or a worktree other than the current one and main's.
 *
 * @param {{
 *   cwd: string;
 *   merged: { branch: string; head: string; base: string }[];
 *   env?: NodeJS.ProcessEnv;
 * }} options
 *   `merged` holds each merged PR.
 */
export function clean({ cwd, merged, env = process.env }) {
  const git = (args, at = cwd) =>
    execFileSync("git", args, { cwd: at, encoding: "utf8", env, stdio: "pipe" }).trimEnd();
  const kept = [];
  const changed = (path) => git(["status", "--porcelain", "--untracked-files=no"], path) !== "";

  git(["fetch", "--prune", "--quiet", "origin"]);
  const worktrees = listWorktrees(git);
  const [main] = worktrees;
  const here = realpathSync.native(git(["rev-parse", "--show-toplevel"]));
  const absorbed = absorbedCommits(
    git,
    cwd,
    env,
    merged.filter(({ base }) => base === "main").map(({ head }) => head),
  );
  const mergedTips = new Set(merged.map(({ branch, head }) => `${branch} ${head}`));
  const finished = (branch, tip) => absorbed.has(tip) || mergedTips.has(`${branch} ${tip}`);
  /** Removes a worktree and its development folders. Returns false once it recorded why not. */
  const remove = (name, path) => {
    try {
      const reason = removeWorktree(git, path);
      if (reason) {
        kept.push(`${name}: ${path} ${reason}`);
        return false;
      }
    } catch (error) {
      kept.push(`${name}: could not remove ${path}. ${firstLine(error)}`);
      return false;
    }
    cleanHome(checkoutHome(path, env).home, developmentFolders, kept);
    return true;
  };

  for (const line of git(["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"])
    .split("\n")
    .filter(Boolean)) {
    const [branch, tip] = line.split(" ");
    if (branch === "main" || !finished(branch, tip)) continue;
    const worktree = worktrees.find((item) => item.branch === branch);
    if (worktree === main) {
      if (changed(main.path)) {
        kept.push(`${branch}: ${main.path} has uncommitted changes`);
        continue;
      }
      // Main may be checked out in another worktree.
      try {
        git(["switch", "--quiet", "main"], main.path);
      } catch {
        git(["switch", "--quiet", "--detach", "origin/main"], main.path);
      }
    } else if (worktree?.path === here) {
      kept.push(`${branch}: run this from the main checkout to remove ${here}`);
      continue;
    } else if (worktree && !remove(branch, worktree.path)) continue;
    git(["branch", "--quiet", "--delete", "--force", branch]);
    console.log(`Deleted ${branch}`);
  }

  for (const { path, branch, head } of worktrees) {
    if (path === main.path || path === here || branch === "main") continue;
    if (finished(branch, head)) {
      if (!branch && remove("detached", path)) console.log(`Deleted ${path}`);
      continue;
    }
    // An orphan branch has no commit yet, which Git lists as zeros.
    const own = !/^0+$/.test(head) && git(["rev-list", "--count", `origin/main..${head}`]) !== "0";
    const reason = own ? "has commits not found in a known merged PR" : "has no commits of its own";
    kept.push(`${branch ?? "detached"}: ${path} ${reason}`);
  }

  // Main moves only forward, so nothing that exists only on it is lost.
  const behind =
    git(["branch", "--list", "main"]) !== "" &&
    git(["rev-list", "--count", "origin/main..main"]) === "0" &&
    git(["rev-list", "--count", "main..origin/main"]) !== "0";
  if (behind) {
    const holder = listWorktrees(git).find((item) => item.branch === "main");
    if (!holder) git(["branch", "--force", "main", "origin/main"]);
    else if (!changed(holder.path))
      git(["merge", "--quiet", "--ff-only", "origin/main"], holder.path);
    else kept.push(`main: ${holder.path} has uncommitted changes`);
  }

  return kept;
}

/**
 * Removes the builds of the linked worktree at `cwd`, which stay outside it and would outlive it.
 * Returns why it kept a folder.
 *
 * @param {{ cwd: string; env?: NodeJS.ProcessEnv }} options
 */
export function cleanBuilds({ cwd, env = process.env }) {
  const git = (...args) => execFileSync("git", args, { cwd, encoding: "utf8", env }).trimEnd();
  const root = realpathSync.native(git("rev-parse", "--show-toplevel"));
  // Git makes it a file only in a linked worktree.
  if (!lstatSync(join(root, ".git")).isFile()) {
    throw new Error("The main checkout keeps its builds. Run this in a worktree");
  }
  const kept = [];
  cleanHome(checkoutHome(root, env).home, buildFolders, kept);
  return kept;
}

/**
 * Removes what checkouts that no longer exist left behind, however they went: `clean`, T3 Code, a
 * crash, or a manual delete. It deletes a build home whole once the checkout its `owner` file
 * names is gone, and stamps the homes of registered worktrees that have none. A home that records
 * no owner of its own may belong to a clone that has not run a command since, so it stays. Beside
 * the worktrees and in the build folder, it deletes folders that hold only what setup generates.
 * Returns what it kept, which no rerun changes.
 *
 * @param {{ cwd: string; env?: NodeJS.ProcessEnv }} options
 */
export function sweep({ cwd, env = process.env }) {
  const git = (args) =>
    execFileSync("git", args, { cwd, encoding: "utf8", env, stdio: "pipe" }).trimEnd();
  const kept = [];
  const unowned = [];
  // Another worktree's settle can sweep at the same time and delete an entry first.
  const settled = (path, step) => {
    try {
      step();
    } catch (error) {
      if (error?.code !== "ENOENT") kept.push(`${path}: ${firstLine(error)}`);
    }
  };
  const worktrees = listWorktrees(git);
  for (const { path } of worktrees) {
    const { home } = checkoutHome(path, env);
    settled(path, () => {
      if (!gone(path) && existsSync(home)) claimHome(path, env);
    });
  }
  const root = devCache(env);
  for (const name of existsSync(root) ? readdirSync(root) : []) {
    const home = join(root, name);
    // A sweep that could not finish deleting left it.
    if (/^[0-9a-f]{12}\.gone$/.test(name)) {
      settled(home, () => rmSync(home, { recursive: true, force: true, maxRetries: 3 }));
      continue;
    }
    // Other names belong to shared caches or to whoever made them.
    if (!/^[0-9a-f]{12}$/.test(name)) continue;
    settled(home, () => {
      if (!lstatSync(home).isDirectory()) return;
      const owner = join(home, "owner");
      const path = existsSync(owner) ? readFileSync(owner, "utf8") : undefined;
      if (path === undefined || checkoutHome(path, env).key !== name) unowned.push(home);
      else if (gone(path)) removeHome(home, path);
    });
  }
  if (unowned.length > 0) {
    kept.push(`${unowned.join(", ")}: no owner recorded. Run a mise task in its checkout first`);
  }
  const linked = worktrees.slice(1).map(({ path }) => dirname(path));
  for (const parent of new Set([root, ...linked])) {
    for (const name of existsSync(parent) ? readdirSync(parent) : []) {
      const path = join(parent, name);
      settled(path, () => {
        if (!leftover(path)) return;
        rmSync(path, { recursive: true, maxRetries: 3 });
        console.log(`Deleted ${path}`);
      });
    }
  }
  return kept;
}

/** Only a missing checkout on a drive that is there. An absent drive and a denied read keep it. */
function gone(path) {
  try {
    statSync(join(path, ".git"));
    return false;
  } catch (error) {
    if (error?.code !== "ENOENT" && error?.code !== "ENOTDIR") return false;
    return existsSync(parse(path).root);
  }
}

/**
 * Moves the home aside before deleting it, so a checkout re-created at the same path starts a new
 * one, and a home that a busy file kept still names its owner.
 */
function removeHome(home, owner) {
  const doomed = `${home}.gone`;
  rmSync(doomed, { recursive: true, force: true, maxRetries: 3 });
  renameSync(home, doomed);
  if (!gone(owner)) {
    try {
      renameSync(doomed, home);
      return;
    } catch {
      // The re-created checkout already started a new home.
    }
  }
  rmSync(doomed, { recursive: true, force: true, maxRetries: 3 });
  console.log(`Deleted ${home}`);
}

/** A folder that a removed worktree left, holding only node_modules and setup's links. */
function leftover(path) {
  if (!lstatSync(path).isDirectory() || existsSync(join(path, ".git"))) return false;
  const entries = readdirSync(path);
  if (!entries.includes("node_modules")) return false;
  return entries.every(
    (name) =>
      name === "node_modules" ||
      (name === ".agents" && readdirSync(join(path, name)).every((n) => n === "node_modules")) ||
      (name === ".claude" &&
        readdirSync(join(path, name)).every((link) => isSetupLinkEntry(path, `.claude/${link}`))),
  );
}

const buildFolders = ["t", "core"];
const developmentFolders = [...buildFolders, "archive", "workspace", "tools"];

const generated = new Set([
  "node_modules/",
  ".agents/node_modules/",
  ".playwright-cli/",
  ".audit/",
  "dist/",
  "target/",
  "src-tauri/gen/",
  "src-tauri/binaries/",
]);

const claudeLinks = ["skills", "agents"];

function setupLink(path, name) {
  const link = join(path, ".claude", name);
  if (!lstatSync(link, { throwIfNoEntry: false })?.isSymbolicLink()) return;
  const target = resolve(dirname(link), readlinkSync(link));
  if (relative(target, join(path, ".agents", name)) === "") return link;
}

function isSetupLinkEntry(path, entryName) {
  return claudeLinks.some(
    (name) =>
      (entryName === `.claude/${name}` || entryName === `.claude/${name}/`) &&
      Boolean(setupLink(path, name)),
  );
}

function removeWorktree(git, path) {
  const status = git(
    ["status", "--porcelain", "-z", "--untracked-files=normal", "--ignored=matching"],
    path,
  );
  for (const entry of status.split("\0")) {
    if (!entry) continue;
    const name = entry.slice(3);
    if (entry.startsWith("?? ")) return `contains untracked ${name}`;
    if (!entry.startsWith("!! ")) return "has uncommitted changes";
    if ([...generated].some((folder) => name.startsWith(folder))) continue;
    if (isSetupLinkEntry(path, name)) continue;
    return `contains ignored ${name}`;
  }
  git(["worktree", "remove", path]);
  // Git for Windows can leave the dangling setup junctions behind.
  let removedLink = false;
  for (const name of claudeLinks) {
    const link = setupLink(path, name);
    if (link) {
      unlinkSync(link);
      removedLink = true;
    }
  }
  if (removedLink) {
    for (const dir of [join(path, ".claude"), path]) {
      try {
        rmdirSync(dir, { maxRetries: 3 });
      } catch (error) {
        if (error?.code !== "ENOENT" && error?.code !== "ENOTEMPTY") throw error;
      }
    }
  }
  // Git can leave generated folders such as node_modules behind. Nothing else was there.
  rmSync(path, { recursive: true, force: true, maxRetries: 3 });
  if (existsSync(path)) return "still exists";
}

function cleanHome(home, folders, kept) {
  function directory(path) {
    try {
      const stat = lstatSync(path, { throwIfNoEntry: false });
      if (!stat) return false;
      if (stat.isDirectory()) return true;
      kept.push(`${path}: skipping link or file`);
    } catch (error) {
      kept.push(`${path}: ${firstLine(error)}`);
    }
    return false;
  }
  if (!directory(home)) return;
  for (const name of folders) {
    const folder = join(home, name);
    if (!directory(folder)) continue;
    try {
      rmSync(folder, { recursive: true, maxRetries: 3 });
      console.log(`Deleted ${folder}`);
    } catch (error) {
      kept.push(`${folder}: ${firstLine(error)}`);
    }
  }
}

/** Commits in merged PR heads that main lacks. A branch that only branched from main has none. */
function absorbedCommits(git, cwd, env, heads) {
  if (heads.length === 0) return new Set();
  const present = execFileSync("git", ["cat-file", "--batch-check=%(objectname) %(objecttype)"], {
    cwd,
    env,
    encoding: "utf8",
    input: heads.join("\n"),
  })
    .split("\n")
    .filter((line) => line.endsWith(" commit"))
    .map((line) => line.split(" ")[0]);
  if (present.length === 0) return new Set();
  return new Set(
    git(["rev-list", ...present, "--not", "origin/main"])
      .split("\n")
      .filter(Boolean),
  );
}

function listWorktrees(git) {
  return git(["worktree", "list", "--porcelain", "-z"])
    .split("\0\0")
    .filter(Boolean)
    .map((block) => {
      const fields = Object.fromEntries(
        block.split("\0").map((field) => {
          const space = field.indexOf(" ");
          return space === -1 ? [field, ""] : [field.slice(0, space), field.slice(space + 1)];
        }),
      );
      return {
        path: existsSync(fields.worktree) ? realpathSync.native(fields.worktree) : fields.worktree,
        branch: fields.branch?.replace(/^refs\/heads\//, ""),
        head: fields.HEAD,
      };
    });
}

function firstLine(error) {
  return String(error.stderr || error.message)
    .trim()
    .split("\n")[0];
}
