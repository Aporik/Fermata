---
name: playwright-cli
description: Automate browser interactions, test web pages and work with Playwright tests.
allowed-tools: Bash(./.agents/node_modules/.bin/playwright-cli.cmd:*) Bash(./.agents/node_modules/.bin/playwright-cli:*) Bash(playwright-cli:*) Bash(npx playwright:*) Bash(npx --no-install playwright:*)
---

# Browser Automation with playwright-cli

Use host `preview_*` tools when the user asks for shared browser work. For local UI preview checks and automated Playwright runs in Fermata, run `./.agents/node_modules/.bin/playwright-cli.cmd` from the repo root (omit `.cmd` on Unix). If missing, run `npm ci --prefix .agents --ignore-scripts`.

## Quick start

```powershell
# open and navigate
./.agents/node_modules/.bin/playwright-cli.cmd open http://127.0.0.1:16000
# interact using snapshot refs (e15, etc.)
./.agents/node_modules/.bin/playwright-cli.cmd snapshot
./.agents/node_modules/.bin/playwright-cli.cmd click e15
./.agents/node_modules/.bin/playwright-cli.cmd type "query"
./.agents/node_modules/.bin/playwright-cli.cmd press Enter
# screenshot (snapshot is usually cheaper) and close
./.agents/node_modules/.bin/playwright-cli.cmd screenshot --filename=page.png
./.agents/node_modules/.bin/playwright-cli.cmd close
```

If `open` cannot find Chrome, pass `--browser msedge`.

## Windows URLs with `&`

`cmd.exe` and PowerShell treat `&` as a command separator, truncating query strings. Escape `&` with `^&` in `cmd.exe`, or use `--%` in PowerShell:

```powershell
./.agents/node_modules/.bin/playwright-cli.cmd --% goto "http://127.0.0.1:16000/?variant=components&theme=dark"
```

## Snapshots

Each command returns a snapshot revision (`r1`, `r2`, ...). Small changes print an inline diff (`-` removed, `+` added, `...` unchanged siblings, `- None` unchanged) so you do not need to open the snapshot file. When an action prints no diff, such as on the first revision, run `snapshot` and read its output. `snapshot` writes no file, so the newest `.playwright-cli/*.yml` can be stale. Do not read page state from it. Use `find` or `snapshot --depth=4` on large pages.

## References

Read only the guide you need:

- **Full command reference** (core, navigation, mouse, keyboard, tabs, storage, emulation, network, DevTools, WebMCP, `--raw`, open/attach flags, sessions, examples): [references/commands.md](references/commands.md)
- **Running and debugging Playwright tests**: [references/playwright-tests.md](references/playwright-tests.md)
- **Request mocking**: [references/request-mocking.md](references/request-mocking.md)
- **Running Playwright code**: [references/running-code.md](references/running-code.md)
- **Browser session management and attaching**: [references/session-management.md](references/session-management.md)
- **Storage state (cookies, localStorage)**: [references/storage-state.md](references/storage-state.md)
- **Test generation (plan / generate / heal)**: [references/test-generation.md](references/test-generation.md)
- **Tracing**: [references/tracing.md](references/tracing.md)
- **Video recording**: [references/video-recording.md](references/video-recording.md)
- **Attaching screenshots and videos to PRs**: [references/pr-attachments.md](references/pr-attachments.md)
- **Inspecting element attributes**: [references/element-attributes.md](references/element-attributes.md)
