import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { checkout, checkoutHome } from "./checkout.mjs";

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
    const homes = execFileSync("git", ["worktree", "list", "--porcelain", "-z"], {
      encoding: "utf8",
    })
      .split("\0")
      .filter((line) => line.startsWith("worktree "))
      .map((line) => line.slice("worktree ".length))
      .filter((path) => existsSync(path))
      .map((path) => checkoutHome(realpathSync.native(path)).home);
    const root = dirname(homes[0]);
    for (const name of readdirSync(root)) {
      const home = join(root, name);
      if (homes.includes(home)) continue;
      console.log(`Deleting ${home}`);
      rmSync(home, { recursive: true });
    }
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
