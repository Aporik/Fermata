import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import test from "node:test";

const implicitSkills = new Set(["design", "playwright-cli", "verify-fermata"]);

test("only allowlisted skills can be implicitly invoked in Claude and Codex", () => {
  const names = readdirSync(".agents/skills");
  for (const allowed of implicitSkills) {
    assert.ok(names.includes(allowed), `allowlisted skill is missing: ${allowed}`);
  }
  for (const name of names) {
    const skill = `.agents/skills/${name}`;
    const policy = `${skill}/agents/openai.yaml`;
    const [, frontmatter] = readFileSync(`${skill}/SKILL.md`, "utf8").split(/^---\r?$/m);
    const expectManual = !implicitSkills.has(name);
    assert.equal(
      /^disable-model-invocation: true\r?$/m.test(frontmatter),
      expectManual,
      `${name}: disable-model-invocation`,
    );
    assert.equal(
      existsSync(policy) &&
        /^ +allow_implicit_invocation: false\r?$/m.test(readFileSync(policy, "utf8")),
      expectManual,
      `${name}: allow_implicit_invocation`,
    );
  }
});
