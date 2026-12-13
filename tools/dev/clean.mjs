import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { checkoutHome } from "./checkout.mjs";

/**
 * Removes what finished work leaves behind. A branch is finished when a merged PR's head is its
 * tip, so a squash merge counts and a commit made after the PR keeps the branch. Running it again
 * changes nothing. Returns why it kept a finished branch or a folder.
 *
 * @param {{ cwd: string; merged: Map<string, string>; env?: NodeJS.ProcessEnv }} options
 *   `merged` maps the head branch of each merged PR to its head commit.
 */
export function clean({ cwd, merged, env = process.env }) {
  const git = (args, at = cwd) =>
    execFileSync("git", args, { cwd: at, encoding: "utf8", env }).trim();
  const kept = [];
  const changed = (path) => git(["status", "--porcelain", "--untracked-files=no"], path) !== "";

  git(["fetch", "--prune", "--quiet", "origin"]);
  const worktrees = listWorktrees(git);
  const [main] = worktrees;
  const here = realpathSync.native(git(["rev-parse", "--show-toplevel"]));

  for (const line of git(["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"])
    .split("\n")
    .filter(Boolean)) {
    const [branch, tip] = line.split(" ");
    if (branch === "main" || merged.get(branch) !== tip) continue;
    const worktree = worktrees.find((item) => item.branch === branch);
    if (worktree && changed(worktree.path)) {
      kept.push(`${branch}: ${worktree.path} has uncommitted changes`);
      continue;
    }
    if (worktree === main) {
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
        git(["worktree", "remove", worktree.path]);
      } catch (error) {
        kept.push(`${branch}: git could not remove ${worktree.path}. ${firstLine(error)}`);
        continue;
      }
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

  // Build and data folders of checkouts that git no longer lists, including other clones.
  const homes = listWorktrees(git).map((item) => checkoutHome(item.path, env).home);
  const root = dirname(homes[0]);
  for (const name of existsSync(root) ? readdirSync(root) : []) {
    const home = join(root, name);
    if (homes.includes(home)) continue;
    try {
      rmSync(home, { recursive: true, maxRetries: 3 });
      console.log(`Deleted ${home}`);
    } catch (error) {
      kept.push(`${home}: a running program may hold it. ${firstLine(error)}`);
    }
  }
  return kept;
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
