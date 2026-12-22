import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";
import test from "node:test";
import { checkoutHome, claimHome } from "./checkout.mjs";
import { clean, cleanBuilds, sweep } from "./clean.mjs";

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
  writeFileSync(
    join(repo, ".gitignore"),
    "node_modules/\n/dist/\n/target/\n/src-tauri/gen/\n/.audit/\n/.claude/agents\n/.claude/skills\n.env\n",
  );
  for (const name of ["skills", "agents"]) {
    mkdirSync(join(repo, ".agents", name), { recursive: true });
    writeFileSync(join(repo, ".agents", name, "example.md"), name);
  }
  git(repo, "add", ".gitignore", ".agents");
  commit(repo, "base");
  git(repo, "push", "--quiet", "--set-upstream", "origin", "main");

  const merged = [];
  const merge = (branch, head, base = "main") => merged.push({ branch, head, base });
  const forget = (branch) => {
    const index = merged.findIndex((pr) => pr.branch === branch);
    return merged.splice(index, 1)[0].head;
  };
  const worktree = (branch) => {
    const path = join(root, branch);
    git(repo, "worktree", "add", "--quiet", "-b", branch, path, "main");
    merge(branch, commit(path, branch));
    git(path, "push", "--quiet", "origin", branch);
    mkdirSync(join(home(path), "t"), { recursive: true });
    return path;
  };
  const done = worktree("done");
  for (const name of ["core", "archive", "workspace", "tools", "webview", "custom"]) {
    mkdirSync(join(home(done), name));
    writeFileSync(join(home(done), name, "data"), name);
  }
  for (const name of [
    "node_modules",
    "dist",
    "target",
    ".agents/node_modules",
    ".audit",
    "src-tauri/gen",
  ]) {
    mkdirSync(join(done, name), { recursive: true });
    writeFileSync(join(done, name, "generated"), name);
  }
  // playwright-cli ignores its own folder.
  mkdirSync(join(done, ".playwright-cli"));
  writeFileSync(join(done, ".playwright-cli", ".gitignore"), "*\n");
  writeFileSync(join(done, ".playwright-cli", "console.log"), "log");
  mkdirSync(join(done, ".claude"));
  for (const name of ["skills", "agents"]) {
    const target = join(done, ".agents", name);
    symlinkSync(
      process.platform === "win32" ? target.toUpperCase() : target,
      join(done, ".claude", name),
      "junction",
    );
  }
  const personal = worktree("personal");
  mkdirSync(join(personal, ".claude", "skills"), { recursive: true });
  writeFileSync(join(personal, ".claude", "skills", "notes"), "local");
  const personalAgents = worktree("personal-agents");
  mkdirSync(join(personalAgents, ".claude", "agents"), { recursive: true });
  writeFileSync(join(personalAgents, ".claude", "agents", "notes"), "local");
  const ignored = worktree("ignored");
  writeFileSync(join(ignored, ".env"), "local");
  const locked = worktree("locked");
  git(repo, "worktree", "lock", locked);
  mkdirSync(join(home(locked), "workspace"));
  const scratch = worktree("scratch");
  writeFileSync(join(scratch, "notes"), "local");
  git(scratch, "config", "status.showUntrackedFiles", "no");
  // GitHub lists the newest PR first, and an older one can have the same branch name.
  const reused = worktree("reused");
  merge("reused", git(repo, "rev-parse", "main"));
  const later = worktree("later");
  commit(later, "after-merge");
  const edited = worktree("edited");
  writeFileSync(join(edited, "edited"), "changed");
  git(repo, "branch", "open");
  // The PR's head branch has another name on GitHub.
  const renamed = worktree("renamed");
  merge("renamed-on-github", forget("renamed"));
  // A delegate's branch that the merged head builds on.
  const absorbed = worktree("absorbed");
  const absorbedHead = forget("absorbed");
  const final = join(root, "final");
  git(repo, "worktree", "add", "--quiet", "-b", "final", final, "absorbed");
  merge("final", commit(final, "final"));
  const detached = (name, commit) => {
    const path = join(root, name);
    git(repo, "worktree", "add", "--quiet", "--detach", path, commit);
    mkdirSync(join(home(path), "t"), { recursive: true });
    return path;
  };
  const reviewed = detached("reviewed", absorbedHead);
  const fresh = detached("fresh", "main");
  // The parent's own PR is still open when the PR stacked on it merges into it.
  const parent = worktree("parent");
  forget("parent");
  const child = join(root, "child");
  git(repo, "worktree", "add", "--quiet", "-b", "child", child, "parent");
  merge("child", commit(child, "child"), "parent");
  git(repo, "worktree", "add", "--quiet", "--orphan", "-b", "orphan", join(root, "orphan"));
  // The checkout that runs clean sits on merged work too.
  git(repo, "switch", "--quiet", "--create", "here");
  merge("here", commit(repo, "here"));
  mkdirSync(join(home(repo), "t"), { recursive: true });
  mkdirSync(join(env.FERMATA_DEV_HOME, "fm", "removed"), { recursive: true });

  const other = join(root, "other");
  git(root, "clone", "--quiet", "origin.git", other);
  mkdirSync(join(home(other), "archive"), { recursive: true });
  const linked = worktree("linked");
  rmSync(home(linked), { recursive: true });
  symlinkSync(home(other), home(linked), "junction");
  const partial = worktree("partial");
  const linkedArchive = join(home(partial), "archive");
  symlinkSync(join(home(other), "archive"), linkedArchive, "junction");
  const newest = commit(other, "newest");
  git(other, "push", "--quiet", "origin", "main");

  for (const run of [1, 2]) {
    const kept = clean({ cwd: repo, merged, env });
    assert.ok(existsSync(join(home(other), "archive")), "another clone lost its Archive");
    assert.ok(existsSync(join(env.FERMATA_DEV_HOME, "fm", "removed")));
    const report = kept.join("\n");
    assert.match(report, /^edited: .* uncommitted changes$/m);
    assert.match(report, /^ignored: .*\.env/m);
    assert.match(report, /^locked: .*could not remove/m);
    assert.match(report, /^personal: .*\.claude\/skills/m);
    assert.match(report, /^personal-agents: .*\.claude\/agents/m);
    assert.match(report, /^scratch: .*notes/m);
    assert.match(report, /^later: .*later has commits not found in a known merged PR$/m);
    assert.match(report, /^detached: .*fresh has no commits of its own$/m);
    assert.match(report, /^parent: .*parent has commits not found in a known merged PR$/m);
    assert.match(report, /^orphan: .*orphan has no commits of its own$/m);
    assert.equal(report.match(/^edited: /gm).length, 1, report);
    for (const path of [home(linked), linkedArchive]) {
      assert.equal(
        kept.some((line) => line.startsWith(`${path}:`)),
        run === 1,
        report,
      );
    }
    assert.deepEqual(git(repo, "branch", "--format=%(refname:short)").split("\n"), [
      "edited",
      "ignored",
      "later",
      "locked",
      "main",
      "open",
      "parent",
      "personal",
      "personal-agents",
      "scratch",
    ]);
    assert.equal(git(repo, "branch", "--show-current"), "main");
    assert.equal(git(repo, "rev-parse", "main"), newest);
    assert.equal(existsSync(done), false);
    for (const path of [renamed, absorbed, final, reused, reviewed, child]) {
      assert.equal(existsSync(path), false, path);
    }
    assert.equal(existsSync(join(home(reviewed), "t")), false);
    assert.ok(existsSync(join(home(fresh), "t")));
    assert.equal(existsSync(later), true);
    assert.ok(existsSync(join(parent, "parent")));
    assert.ok(existsSync(join(home(parent), "t")));
    for (const name of ["t", "core", "archive", "workspace", "tools"]) {
      assert.equal(existsSync(join(home(done), name)), false, name);
    }
    for (const name of ["webview", "custom"]) {
      assert.ok(existsSync(join(home(done), name, "data")), name);
    }
    assert.ok(existsSync(join(ignored, ".env")));
    assert.ok(existsSync(join(personal, ".claude", "skills", "notes")));
    assert.ok(existsSync(join(personalAgents, ".claude", "agents", "notes")));
    assert.ok(existsSync(linkedArchive));
    assert.equal(existsSync(join(home(partial), "t")), false);
    assert.ok(existsSync(join(scratch, "notes")));
    assert.ok(existsSync(join(home(ignored), "t")));
    assert.ok(existsSync(join(home(scratch), "t")));
    assert.ok(existsSync(join(home(locked), "workspace")));
    assert.equal(existsSync(home(later)), true);
    assert.equal(existsSync(home(repo)), true);
  }
});

test("cleanBuilds removes only the builds of its own worktree", (t) => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "fermata-builds-")));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = { ...process.env, FERMATA_DEV_HOME: join(root, "cache") };
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, stdio: "pipe" });
  const repo = join(root, "repo");
  git(root, "init", "--quiet", "--initial-branch=main", repo);
  const identity = ["-c", "user.name=test", "-c", "user.email=test@example.com"];
  git(repo, ...identity, "commit", "--quiet", "--allow-empty", "-m", "base");
  const [settled, busy] = ["settled", "busy"].map((name) => {
    git(repo, "worktree", "add", "--quiet", "-b", name, join(root, name));
    return join(root, name);
  });
  const folders = ["t", "core", "archive", "workspace", "tools", "webview"];
  const left = (path) =>
    folders.filter((name) => existsSync(join(checkoutHome(path, env).home, name)));
  for (const path of [repo, settled, busy]) {
    for (const name of folders) {
      mkdirSync(join(checkoutHome(path, env).home, name), { recursive: true });
    }
  }
  mkdirSync(join(settled, "src"));

  assert.throws(() => cleanBuilds({ cwd: repo, env }), /main checkout/);
  const misled = { ...env, GIT_DIR: join(repo, ".git", "worktrees", "settled") };
  assert.throws(() => cleanBuilds({ cwd: repo, env: misled }), /main checkout/);
  for (const cwd of [settled, join(settled, "src")]) {
    assert.deepEqual(cleanBuilds({ cwd, env }), []);
    assert.deepEqual(left(settled), ["archive", "workspace", "tools", "webview"]);
  }
  assert.deepEqual(left(busy), folders);
  assert.deepEqual(left(repo), folders);
});

test("sweep removes what gone checkouts left and keeps what live ones own", (t) => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "fermata-sweep-")));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = { ...process.env, FERMATA_DEV_HOME: join(root, "cache") };
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, stdio: "pipe" });
  const home = (path) => checkoutHome(path, env).home;
  const build = (path) => {
    for (const name of ["t", "core", "archive", "webview"]) {
      mkdirSync(join(home(path), name), { recursive: true });
      writeFileSync(join(home(path), name, "data"), name);
    }
  };
  const repo = join(root, "repo");
  git(root, "init", "--quiet", "--initial-branch=main", repo);
  const identity = ["-c", "user.name=test", "-c", "user.email=test@example.com"];
  git(repo, ...identity, "commit", "--quiet", "--allow-empty", "-m", "base");
  const trees = join(root, "worktrees");
  const worktree = (name) => {
    const path = join(trees, name);
    git(repo, "worktree", "add", "--quiet", "-b", name, path);
    return path;
  };

  build(repo);
  // Worktrees made before owner files existed have none.
  const live = worktree("live");
  build(live);
  mkdirSync(join(live, "node_modules"));
  const claimed = join(root, "claimed");
  git(root, "clone", "--quiet", repo, claimed);
  claimHome(claimed, env);
  build(claimed);
  // Another clone that has not run a command since owner files began.
  const unclaimed = join(root, "unclaimed");
  git(root, "clone", "--quiet", repo, unclaimed);
  build(unclaimed);
  // T3 Code removes a worktree with Git after its settle deleted the builds.
  const removed = worktree("removed");
  claimHome(removed, env);
  build(removed);
  git(repo, "worktree", "remove", removed);
  // A crash or a manual delete leaves the registration behind.
  const deleted = worktree("deleted");
  claimHome(deleted, env);
  build(deleted);
  rmSync(deleted, { recursive: true });
  // An owner file copied from another home names a checkout that hashes elsewhere.
  const copied = join(root, "copied");
  build(copied);
  writeFileSync(join(home(copied), "owner"), join(root, "gone"));
  const linked = join(root, "linked");
  symlinkSync(home(claimed), home(linked), "junction");
  // A clone on a drive that is unplugged now.
  const letter = "QRSTUVWXYZ".split("").find((drive) => !existsSync(`${drive}:\\`));
  const unplugged = process.platform === "win32" && letter ? `${letter}:\\clone` : undefined;
  if (unplugged) {
    build(unplugged);
    writeFileSync(join(home(unplugged), "owner"), unplugged);
  }
  // A sweep that could not finish deleting.
  const unfinished = `${home(join(root, "unfinished"))}.gone`;
  mkdirSync(join(unfinished, "t"), { recursive: true });
  const shared = join(env.FERMATA_DEV_HOME, "fm", "sidecars");
  mkdirSync(shared);
  const leftovers = [join(trees, "left"), join(env.FERMATA_DEV_HOME, "fm", "wt-left")];
  for (const path of leftovers) {
    mkdirSync(join(path, "node_modules", ".pnpm"), { recursive: true });
    mkdirSync(join(path, ".agents", "node_modules"), { recursive: true });
    mkdirSync(join(path, ".claude"));
    symlinkSync(join(path, ".agents", "skills"), join(path, ".claude", "skills"), "junction");
  }
  const notes = join(trees, "notes");
  mkdirSync(join(notes, "node_modules"), { recursive: true });
  writeFileSync(join(notes, "notes.md"), "local");

  for (const run of [1, 2]) {
    const kept = sweep({ cwd: live, env });
    assert.equal(kept.length, 1, kept.join("\n"));
    for (const path of [unclaimed, copied]) assert.ok(kept[0].includes(home(path)), kept[0]);
    assert.match(kept[0], /no owner recorded/);
    for (const path of [repo, live, claimed, unclaimed, copied]) {
      for (const name of ["t", "archive", "webview"]) {
        assert.ok(existsSync(join(home(path), name, "data")), `run ${run}: ${path} ${name}`);
      }
    }
    for (const path of [removed, deleted]) assert.equal(existsSync(home(path)), false, path);
    if (unplugged) assert.ok(existsSync(join(home(unplugged), "archive", "data")));
    assert.equal(existsSync(unfinished), false);
    assert.ok(existsSync(join(home(linked), "t", "data")));
    assert.ok(existsSync(shared));
    for (const path of leftovers) assert.equal(existsSync(path), false, path);
    assert.ok(existsSync(join(notes, "notes.md")));
    assert.ok(existsSync(join(live, "node_modules")));
  }
  // The first sweep recorded the worktree's owner, so its home goes once the worktree does.
  git(repo, "worktree", "remove", live, "--force");
  sweep({ cwd: repo, env });
  assert.equal(existsSync(home(live)), false);
});

test("commands of one checkout can claim its home at once", async () => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "fermata-claim-")));
  try {
    const env = { ...process.env, FERMATA_DEV_HOME: join(root, "cache") };
    const checkouts = Array.from({ length: 50 }, (_, index) => join(root, `checkout-${index}`));
    const script = `
      import { claimHome } from ${JSON.stringify(pathToFileURL(join(import.meta.dirname, "checkout.mjs")).href)};
      while (Date.now() < ${Date.now() + 1500});
      for (const checkout of ${JSON.stringify(checkouts)}) claimHome(checkout);
    `;
    const runs = Array.from({ length: 6 }, () =>
      promisify(execFile)(process.execPath, ["--input-type=module", "-e", script], { env }),
    );
    await Promise.all(runs);
    for (const checkout of checkouts) {
      const { home } = checkoutHome(checkout, env);
      assert.equal(readFileSync(join(home, "owner"), "utf8"), checkout);
      assert.deepEqual(readdirSync(home), ["owner"]);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
