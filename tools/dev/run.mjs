import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, realpathSync, symlinkSync, unlinkSync } from "node:fs";
import { join } from "node:path";
import { checkout, claimHome } from "./checkout.mjs";
import { clean, cleanBuilds, sweep } from "./clean.mjs";
import { writeAppNotices, writeSidecarNotices } from "./notices.mjs";
import { seedBuild } from "./seed.mjs";
import { fetchSidecars, toolsFolder } from "./sidecars.mjs";

const [command, ...args] = process.argv.slice(2);
const root = realpathSync.native(process.cwd());
const { port, coreTarget, ...env } = checkout(root);
// A subfolder gets a home of its own, which no checkout should claim.
if (existsSync(join(root, ".git"))) claimHome(root);
// Tests and checks run the same pinned programs that the app bundles.
env.FERMATA_TOOLS = toolsFolder();
Object.assign(process.env, env);

switch (command) {
  case "paths":
    console.log(JSON.stringify({ port, coreTarget, ...env }, null, 2));
    break;
  case "sidecars":
    await fetchSidecars(root);
    break;
  case "notices":
    writeAppNotices(root);
    break;
  case "notices:sidecars":
    await fetchSidecars(root);
    writeSidecarNotices(root);
    break;
  case "skills":
    // Claude Code reads only this folder. Committed links break where Git disables symlinks.
    mkdirSync(".claude", { recursive: true });
    for (const name of ["skills", "agents"]) {
      const link = `.claude/${name}`;
      const entry = lstatSync(link, { throwIfNoEntry: false });
      if (entry?.isSymbolicLink() && !existsSync(link)) unlinkSync(link);
      else if (entry) continue;
      symlinkSync(join(root, ".agents", name), link, "junction");
    }
    break;
  case "clean": {
    let merged = [];
    try {
      const prs = JSON.parse(
        execFileSync(
          "gh",
          [
            "pr",
            "list",
            "--state",
            "merged",
            "--limit",
            "10000",
            "--json",
            "headRefName,headRefOid,baseRefName",
          ],
          { encoding: "utf8" },
        ),
      );
      merged = prs.map((pr) => ({
        branch: pr.headRefName,
        head: pr.headRefOid,
        base: pr.baseRefName,
      }));
    } catch (error) {
      console.warn(`Keeping every branch, because gh could not list merged PRs. ${error.message}`);
    }
    for (const reason of clean({ cwd: process.cwd(), merged })) console.warn(`Kept ${reason}`);
    for (const reason of sweep({ cwd: process.cwd() })) console.warn(`Kept ${reason}`);
    break;
  }
  case "clean:builds": {
    const kept = cleanBuilds({ cwd: process.cwd() });
    for (const reason of kept) console.warn(`Kept ${reason}`);
    // T3 Code then keeps the worktree, which is the only way back to its builds.
    if (kept.length > 0) process.exitCode = 1;
    // T3 Code removes worktrees without running anything, so each settle catches up on those.
    // Its failure must not keep this worktree.
    try {
      for (const reason of sweep({ cwd: process.cwd() })) console.warn(`Kept ${reason}`);
    } catch (error) {
      console.warn(`Could not sweep other checkouts. ${error.message}`);
    }
    break;
  }
  case "core":
  case "cargo": {
    if (command === "core") process.env.CARGO_TARGET_DIR = coreTarget;
    seedBuild(root, process.env.CARGO_TARGET_DIR);
    const child = spawnSync("cargo", args, { stdio: "inherit" });
    if (child.error) throw child.error;
    process.exitCode = child.status ?? 1;
    break;
  }
  case "dev":
  case "dev:ui": {
    const { createServer } = await import("vite");
    const host = "127.0.0.1";
    const server = await createServer({
      mode: command === "dev" ? "desktop" : "preview",
      server: { host, port, strictPort: true },
    });
    await server.listen();
    server.printUrls();
    if (command === "dev") {
      try {
        seedBuild(root, process.env.CARGO_TARGET_DIR);
        const { run } = await import("@tauri-apps/cli");
        const config = { build: { devUrl: `http://${host}:${port}` } };
        await run(["dev", "--config", JSON.stringify(config)]);
      } finally {
        await server.close();
      }
    }
    break;
  }
  case "build": {
    const { run } = await import("@tauri-apps/cli");
    await run(["build", ...args]);
    break;
  }
  default:
    throw new Error(`Unknown development command: ${command}`);
}
