import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const docs = /^(\.agents\/|docs\/|[^/]+\.md$)/;
// `check:desktop` compares the bindings with the Rust commands, and Tauri's build script requires the
// font license.
const ui = /^src\/(?!desktop\/bindings\.ts$|ui\/fonts\/OFL\.txt$)/;
const desktopSource = /^src-tauri\/src\//;
// Everything that `check:notices` reads, so list here what `notices.mjs` starts to read.
const noticeInputs =
  /^((.*\/)?Cargo\.(toml|lock)|pnpm-lock\.yaml|package\.json|rust-toolchain\.toml|mise\.toml|\.gitattributes|\.github\/.*|src-tauri\/licenses\/.*|tools\/dev\/.*)$/;

/**
 * The checks that a change to these files needs. `check:ui` and `check:ci` always run. A path skips
 * a check only when a pattern above shows that the check does not read it. main runs every check of
 * a change to code, because a newer push cancels the run of an older one.
 */
export function scope(files, { main = false } = {}) {
  const code = files.filter((file) => !docs.test(file));
  const rust = main ? code : code.filter((file) => !ui.test(file));
  const core = main ? code : rust.filter((file) => !desktopSource.test(file));
  return {
    core: core.length > 0,
    desktop: rust.length > 0,
    // `check:desktop` builds the UI too.
    build: code.length > 0 && rust.length === 0,
    notices: files.some((file) => noticeInputs.test(file)),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  // HEAD^1 is the PR's base or the previous commit on main.
  const files = execFileSync(
    "git",
    ["diff", "--no-renames", "--name-only", "-z", "HEAD^1", "HEAD"],
    {
      encoding: "utf8",
    },
  )
    .split("\0")
    .filter(Boolean);
  const needed = scope(files, { main: process.env.GITHUB_EVENT_NAME === "push" });
  const lines = Object.entries(needed).map(([name, value]) => `${name}=${value}\n`);
  process.stdout.write(lines.join(""));
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, lines.join(""));
}
