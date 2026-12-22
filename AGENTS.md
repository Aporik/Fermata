# Fermata

Fermata is a greenfield rewrite of Aporik/OshiArchive, whose backend became too complex because it owned too much. The rewrite is for code quality. OshiArchive stays the reference for behavior, UX, and finish in real use.

This file, `docs/roadmap.md`, `docs/design.md`, and host or user rules override vendored skills under `.agents/skills/` when they conflict.

## Decisions

Decide and proceed without asking, except where a choice is costly to reverse later. Ask the user before you:

- Change the Archive format or layout, which backups keep after the app changes.
- Delete or overwrite acquired data, or change what Fermata retains.
- Make Fermata own new recovery logic, synchronized state, or guarantees about files edited outside the app.
- Ship a third-party binary or adopt a framework or service the app could not easily leave.

Product decisions live in `docs/roadmap.md`. Read it before changing product behavior. When you or the user settle a decision, update its row under `Product decisions` in the same PR. Write exact names, formats, defaults, and exceptions. Put the reason in the PR description, and list the decisions you made yourself so the user can revisit them. Do not document what code or a test already shows.

## Constraints

- This repo is public and OshiArchive is private. Keep OshiArchive's collected data and personal information out of commits, PRs, and fixtures. Its code may come over.
- Where both apps have a feature, match OshiArchive's behavior and UX before improving on them. Read the read-only clone `M:\repos\OshiArchive-source` and the knowledge cards in the private notes repo `M:\repos\Fermata-notes`, starting from its `cards/INDEX.md`.
- Port OshiArchive code that works well and is good code, in parts or whole. Rewrite what is tangled rather than copying its structure, and keep what Fermata owns as small as the [Decisions](#decisions) list requires.
- Treat the local OshiArchive folder as read-only. It holds the only copy of some data.
- Run the app and tests only against disposable Archives and Workspaces. Get the user's approval before touching real ones.
- Until R1 ships, add no migrations or compatibility code for Workspace schemas or internal APIs. Delete what you replace.

## Git

- Start each task on its own branch from `origin/main` and deliver it as one PR.
- Never add `Co-authored-by` or other attribution trailers or lines to commits or PRs. GitHub copies a branch commit's trailer into the squash commit.
- Locally, run only the checks for what you changed. CI runs the full suite. When only `.agents/`, `docs/`, or root Markdown files change, it runs only `check:ui` and `check:ci`.
- Run `mise run check:archive` after changing `crates/fermata-core/src/archive/`. CI does not run it.
- Run `mise run bindings` and commit `src/desktop/bindings.ts` after changing `src-tauri/src/ipc/mod.rs`. `check:desktop` checks for drift.
- Run `mise run clean` from the main checkout after your PR merges and before you start a task. It deletes merged branches and clean worktrees, and says why it keeps each other worktree. Only worktrees removed by this run lose their builds, development Archive, and Workspace. WebView profiles stay. T3 Code runs `mise run clean:builds` in a worktree when its thread settles, so a thread that continues builds again. Prefer `mise` tasks and host PR or watcher tools over POSIX-only pstack scripts.
- Merge your PR when its required review and CI pass. Enable squash auto-merge when you open it, unless it contains a choice listed under [Decisions](#decisions). Those wait for the user's approval. Until R1 ships, the user reviews UI behavior during [R1 acceptance](docs/first-release.md#r1-acceptance).

## Review

Before opening a PR, review it once at the tier of its riskiest change. When unsure, pick the higher tier. pstack skills load only on request, so read the named skill's `SKILL.md` under `.agents/skills/` and follow it.

| Change                                                                                                                    | Review                                                                                                                                                             |
| ------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Docs, comments, formatting                                                                                                | Review the diff yourself                                                                                                                                           |
| Features and bug fixes                                                                                                    | One fresh agent that did not write the change, briefed with `.agents/agents/thermo-nuclear-review-subagent.md` and `.agents/skills/thermo-nuclear-review/SKILL.md` |
| Complex refactors, or code touching storage, concurrency, or data integrity, including `crates/fermata-core/src/archive/` | `thermos`                                                                                                                                                          |
| Large architecture changes                                                                                                | `interrogate` on the design before implementing, then `thermos` on the diff                                                                                        |

Fix confirmed defects. Skip taste and speculative findings. Do not review again after fixes unless a fix changes the design or raises the tier. Name the tier and outcome under `## Verification` in the PR description.

## UI

Follow the [design rules](docs/design.md) and build screens from `src/ui/components/` and `src/ui/layout/`.

Solid 2 differs from Solid 1 and React. Before writing UI or TypeScript code, read `node_modules/solid-js/skills/solid-2.0/SKILL.md`, `.agents/skills/typescript-best-practices/SKILL.md`, and the docs for the components you use in `node_modules/@ui-sdk/solid/docs/components/`.

## Browser checks

Use host `preview_*` tools when the user asks for shared browser work. For local UI preview checks and automated Playwright runs, run `./.agents/node_modules/.bin/playwright-cli.cmd` from the repo root. Omit `.cmd` on Unix. If missing, run `npm ci --prefix .agents --ignore-scripts`. Read page state from the output of `snapshot`. It does not write a file, so the newest file in `.playwright-cli/` can be stale.
