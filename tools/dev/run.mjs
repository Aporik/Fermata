import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, realpathSync, symlinkSync } from "node:fs";
import { resolve } from "node:path";
import { checkout } from "./checkout.mjs";
import { clean } from "./clean.mjs";

const [command, ...args] = process.argv.slice(2);
const { port, coreTarget, ...env } = checkout(realpathSync.native(process.cwd()));
Object.assign(process.env, env);

switch (command) {
  case "paths":
    console.log(JSON.stringify({ port, coreTarget, ...env }, null, 2));
    break;
  case "skills":
    // Claude Code reads only this folder. Committed links break where Git disables symlinks.
    if (!existsSync(".claude/skills")) {
      mkdirSync(".claude", { recursive: true });
      symlinkSync(resolve(".agents/skills"), ".claude/skills", "junction");
    }
    break;
  case "clean": {
    let merged = new Map();
    try {
      const prs = JSON.parse(
        execFileSync(
          "gh",
          ["pr", "list", "--state", "merged", "--limit", "200", "--json", "headRefName,headRefOid"],
          { encoding: "utf8" },
        ),
      );
      merged = new Map(prs.map((pr) => [pr.headRefName, pr.headRefOid]));
    } catch (error) {
      console.warn(`Keeping every branch, because gh could not list merged PRs. ${error.message}`);
    }
    const kept = clean({ cwd: process.cwd(), merged });
    for (const reason of kept) console.warn(`Kept ${reason}`);
    break;
  }
  case "core":
  case "cargo": {
    if (command === "core") process.env.CARGO_TARGET_DIR = coreTarget;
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
    await run(["build", "--no-bundle", ...args]);
    break;
  }
  default:
    throw new Error(`Unknown development command: ${command}`);
}
