# Fermata skills

- [t3-pstack 3.0.0](https://github.com/chhoumann/t3-pstack/tree/4c536547ea6e1521caa3e8c33ac46667b3aaa5c2/plugins/pstack) supplies 68 skills and supporting files. Run `$work` for the default workflow. Skills run on request only. Keep `allow_implicit_invocation` in `agents/openai.yaml` and `disable-model-invocation` in `SKILL.md` in agreement. Skip global plugins and session startup hooks. Host delegation and model selection rules take precedence.
- `$design` routes to [Emil Kowalski's skills](https://github.com/emilkowalski/skills/tree/8191efe18fc813cc77854c0b7dc10960d18130fa/skills) by topic, excluding Expo, mobile web, and Swift.
- See [setup](../AGENTS.md) for [Playwright CLI](https://github.com/microsoft/playwright-cli/tree/9d4d8e9a9070b2cb3438e64477b2f2674f52bce0). On upgrades, sync the project skill with the installed `playwright-core/lib/tools/skills/playwright-cli`.
