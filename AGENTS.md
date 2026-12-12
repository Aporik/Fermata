# Fermata

Fermata is a greenfield rewrite of Aporik/OshiArchive.

## Git

- Start each task on its own branch from `origin/main` and deliver it as one PR.
- Locally, run only the checks for what you changed. CI runs the full suite, but skips `check:desktop` when only `.agents/`, `docs/`, or root Markdown files change.
- Merge your PR when checks pass. Get the user's approval first if it changes UI behavior, the Archive format, or a product decision.

## Browser checks

Run `./.agents/node_modules/.bin/playwright-cli.cmd` from the repo root. Omit `.cmd` on Unix. If missing, run `npm ci --prefix .agents --ignore-scripts`.
