import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import test from "node:test";

test("Codex and Claude agree on which skills run only on request", () => {
  for (const name of readdirSync(".agents/skills")) {
    const skill = `.agents/skills/${name}`;
    const policy = `${skill}/agents/openai.yaml`;
    const [, frontmatter] = readFileSync(`${skill}/SKILL.md`, "utf8").split(/^---\r?$/m);
    assert.equal(
      /^disable-model-invocation: true\r?$/m.test(frontmatter),
      existsSync(policy) &&
        /^ +allow_implicit_invocation: false\r?$/m.test(readFileSync(policy, "utf8")),
      name,
    );
  }
});
