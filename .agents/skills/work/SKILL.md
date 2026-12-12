---
name: work
description: Use $work to implement, verify, and deliver a Fermata change in one PR.
disable-model-invocation: true
---

# Work on Fermata

Follow [AGENTS.md](../../../AGENTS.md) for Git, browser checks, and merge approval. For a question, investigation, or plan, stop at the requested result.

## Principles

1. Start a task branch from `origin/main`. Define how to verify the requested outcome.
2. Reproduce bugs before changing code. Make the smallest change that meets the goal. Use [design](../design/SKILL.md) for desktop UI decisions.
3. Verify the changed behavior. Pick focused checks from [mise.toml](../../../mise.toml) and leave the full suite to CI.
   - For UI changes, use `mise run dev:ui` and [Playwright CLI](../playwright-cli/SKILL.md) to exercise the sample channel. Use `mise run dev` for native behavior.
   - After changing Rust commands, run `mise run bindings` and commit the generated types.
   - Test Archive writes and recovery in disposable folders.
4. Review the diff against `origin/main` with [deslop](../deslop/SKILL.md). Open one PR with the goal and verification results.
5. If the change affects UI behavior, the Archive format, or a product decision, get user approval. Merge once checks pass and any required approval is in place.

## Playbooks

Use a [playbook](playbooks/) only when the user requests it. Fermata and host rules take precedence over its defaults.

## Subagents

Work directly by default. When delegating, give each agent a scope and a check. Isolate concurrent writers in separate worktrees and review their diffs.

## Models

Use the current model and reasoning settings unless the user specifies otherwise.
