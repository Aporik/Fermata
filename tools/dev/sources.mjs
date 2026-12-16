// Reads files of upstream repositories at pinned commits, through shallow clones that every
// checkout shares. Nothing here runs code from the fetched repositories, and callers that point a
// tool at a checkout must keep it from doing so.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";

export class Sources {
  #cache;
  #commits = new Map();

  constructor(cache) {
    this.#cache = cache;
  }

  get cache() {
    return this.#cache;
  }

  /** The commit that `ref` (a commit, tag, or `refs/...` name) names in `repo`. */
  commit(repo, ref) {
    const key = `${repo} ${ref}`;
    let commit = this.#commits.get(key);
    if (!commit) {
      const dir = this.#clone(repo);
      git(dir, "fetch", "--quiet", "--depth", "1", "--filter=blob:none", "origin", ref);
      commit = git(dir, "rev-parse", "FETCH_HEAD^{commit}").trim();
      // Keeps the commit reachable for the next run.
      git(dir, "update-ref", `refs/pins/${commit}`, commit);
      this.#commits.set(key, commit);
    }
    return commit;
  }

  /** The text of `path` in `repo` at `ref`, following submodules. */
  read(repo, ref, path) {
    const { dir, commit, rest } = this.#locate(repo, ref, path);
    return git(dir, "cat-file", "blob", `${commit}:${rest}`);
  }

  /** The paths under `folder` in `repo` at `ref`, following submodules. */
  list(repo, ref, folder) {
    const { dir, commit, rest } = this.#locate(repo, ref, folder);
    return git(dir, "ls-tree", "-r", "--name-only", commit, "--", rest || ".")
      .split("\n")
      .filter(Boolean)
      .map((name) => folder + name.slice(rest.length));
  }

  /** A checkout of `repo` at `ref`, for tools that read a whole source tree. */
  checkout(repo, ref) {
    const commit = this.commit(repo, ref);
    const dir = this.#clone(repo);
    git(dir, "checkout", "--quiet", "--force", "--detach", commit);
    return dir;
  }

  /** The repository, commit, and remaining path that hold `path`, entering each submodule. */
  #locate(repo, ref, path) {
    const commit = this.commit(repo, ref);
    const dir = this.#clone(repo);
    const parts = path.split("/");
    for (let i = 1; i < parts.length; i++) {
      const prefix = parts.slice(0, i).join("/");
      const entry = git(dir, "ls-tree", commit, "--", prefix).trim();
      if (!entry.startsWith("160000 commit ")) continue;
      const sub = entry.split(/\s+/)[2];
      const modules = git(dir, "cat-file", "blob", `${commit}:.gitmodules`);
      const url = submoduleUrl(modules, prefix);
      return this.#locate(new URL(url, `${repo}/`).href, sub, parts.slice(i).join("/"));
    }
    return { dir, commit, rest: path };
  }

  #clone(repo) {
    const dir = join(this.#cache, createHash("sha256").update(repo).digest("hex").slice(0, 16));
    if (!existsSync(join(dir, ".git"))) {
      mkdirSync(dir, { recursive: true });
      git(dir, "init", "--quiet");
      git(dir, "remote", "add", "origin", repo);
    }
    return dir;
  }
}

function submoduleUrl(modules, path) {
  for (const block of modules.split(/^\[submodule /m)) {
    const fields = Object.fromEntries(
      [...block.matchAll(/^\s*(\w+)\s*=\s*(.+?)\s*$/gm)].map((match) => [match[1], match[2]]),
    );
    if (fields.path === path) return fields.url;
  }
  throw new Error(`.gitmodules has no submodule at ${path}`);
}

function git(dir, ...args) {
  return execFileSync("git", ["-c", "core.autocrlf=false", ...args], {
    cwd: dir,
    encoding: "utf8",
    maxBuffer: 1 << 28,
    stdio: ["ignore", "pipe", "inherit"],
  });
}
