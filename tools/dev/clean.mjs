import { execFileSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  readlinkSync,
  realpathSync,
  rmdirSync,
  rmSync,
  unlinkSync,
} from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { checkoutHome } from "./checkout.mjs";

/**
 * Removes what finished work leaves behind. A branch is finished when a merged PR's head is its
 * tip, so a squash merge counts and a commit made after the PR keeps the branch. A branch with
 * another name counts too when every commit it adds to main is part of a merged PR's head, which
 * covers a head pushed under a new name and the branches it absorbed. Running it again changes
 * nothing. Returns why it kept a finished branch or a folder.
 *
 * @param {{ cwd: string; merged: Map<string, string>; env?: NodeJS.ProcessEnv }} options
 *   `merged` maps the head branch of each merged PR to its head commit.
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
  const absorbed = absorbedCommits(git, cwd, env, merged);

  for (const line of git(["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"])
    .split("\n")
    .filter(Boolean)) {
    const [branch, tip] = line.split(" ");
    if (branch === "main" || (merged.get(branch) !== tip && !absorbed.has(tip))) continue;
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
    } else if (worktree) {
      try {
        const reason = removeWorktree(git, worktree.path);
        if (reason) {
          kept.push(`${branch}: ${worktree.path} ${reason}`);
          continue;
        }
      } catch (error) {
        kept.push(`${branch}: could not remove ${worktree.path}. ${firstLine(error)}`);
        continue;
      }
      cleanHome(checkoutHome(worktree.path, env).home, kept);
    }
    git(["branch", "--quiet", "--delete", "--force", branch]);
    console.log(`Deleted ${branch}`);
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

function cleanHome(home, kept) {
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
  for (const name of ["t", "core", "archive", "workspace", "tools"]) {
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
function absorbedCommits(git, cwd, env, merged) {
  const heads = [...new Set(merged.values())];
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
      };
    });
}

function firstLine(error) {
  return String(error.stderr || error.message)
    .trim()
    .split("\n")[0];
}
