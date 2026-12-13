import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { checkoutHome } from "./checkout.mjs";
import { clean } from "./clean.mjs";

test("clean removes merged work and keeps everything else", (t) => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "fermata-clean-")));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = {
    ...process.env,
    FERMATA_DEV_HOME: join(root, "cache"),
    GIT_AUTHOR_NAME: "test",
    GIT_AUTHOR_EMAIL: "test@example.com",
    GIT_COMMITTER_NAME: "test",
    GIT_COMMITTER_EMAIL: "test@example.com",
  };
  const git = (cwd, ...args) =>
    execFileSync("git", args, { cwd, env, encoding: "utf8", stdio: "pipe" }).trim();
  const commit = (cwd, file) => {
    writeFileSync(join(cwd, file), file);
    git(cwd, "add", file);
    git(cwd, "commit", "--quiet", "-m", file);
    return git(cwd, "rev-parse", "HEAD");
  };
  const home = (path) => checkoutHome(path, env).home;

  git(root, "init", "--quiet", "--bare", "--initial-branch=main", "origin.git");
  const repo = join(root, "repo");
  git(root, "clone", "--quiet", "origin.git", repo);
  git(repo, "switch", "--quiet", "--create", "main");
  commit(repo, "base");
  git(repo, "push", "--quiet", "--set-upstream", "origin", "main");

  const merged = new Map();
  const worktree = (branch) => {
    const path = join(root, branch);
    git(repo, "worktree", "add", "--quiet", "-b", branch, path, "main");
    merged.set(branch, commit(path, branch));
    git(path, "push", "--quiet", "origin", branch);
    mkdirSync(join(home(path), "t"), { recursive: true });
    return path;
  };
  const done = worktree("done");
  const later = worktree("later");
  commit(later, "after-merge");
  const edited = worktree("edited");
  writeFileSync(join(edited, "edited"), "changed");
  git(repo, "branch", "open");
  // The checkout that runs clean sits on merged work too.
  git(repo, "switch", "--quiet", "--create", "here");
  merged.set("here", commit(repo, "here"));
  mkdirSync(join(home(repo), "t"), { recursive: true });
  mkdirSync(join(env.FERMATA_DEV_HOME, "fm", "removed"), { recursive: true });

  const other = join(root, "other");
  git(root, "clone", "--quiet", "origin.git", other);
  const newest = commit(other, "newest");
  git(other, "push", "--quiet", "origin", "main");

  for (const run of [1, 2]) {
    const kept = clean({ cwd: repo, merged, env });
    assert.equal(kept.length, 1, `run ${run}: ${kept.join(", ")}`);
    assert.match(kept[0], /^edited: .* uncommitted changes$/);
    assert.deepEqual(git(repo, "branch", "--format=%(refname:short)").split("\n"), [
      "edited",
      "later",
      "main",
      "open",
    ]);
    assert.equal(git(repo, "branch", "--show-current"), "main");
    assert.equal(git(repo, "rev-parse", "main"), newest);
    assert.equal(existsSync(done), false);
    assert.equal(existsSync(later), true);
    assert.equal(existsSync(home(done)), false);
    assert.equal(existsSync(home(later)), true);
    assert.equal(existsSync(home(repo)), true);
    assert.equal(existsSync(join(env.FERMATA_DEV_HOME, "fm", "removed")), false);
  }
});
