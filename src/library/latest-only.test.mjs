import assert from "node:assert/strict";
import test from "node:test";
import { createMemo, createRoot, createSignal, flush } from "solid-js";
import { latestOnly } from "./latest-only.ts";

const settle = async () => {
  flush();
  await new Promise((resolve) => setImmediate(resolve));
  flush();
};

/** Calls that the test answers, by their place. */
function calls() {
  const made = [];
  const ask = latestOnly((asked) => {
    const { promise, resolve, reject } = Promise.withResolvers();
    made.push({ asked, resolve, reject });
    return promise;
  });
  return { ask, made, asked: () => made.map((call) => call.asked) };
}

/**
 * Searches as the desktop app runs them: one at a time, each for a second, and one that a newer
 * call replaced while it waited ends at once.
 */
function desktop() {
  const searched = [];
  let newest = 0;
  let turn = Promise.resolve();
  const search = (text) => {
    const number = ++newest;
    const answer = turn.then(async () => {
      if (number < newest) throw new Error("a newer search replaced this one");
      searched.push(text);
      await new Promise((resolve) => setTimeout(resolve, 1000));
      return `found ${text}`;
    });
    turn = answer.catch(() => {});
    return answer;
  };
  return { search, searched };
}

test("typing a word of ten letters searches three times and shows the last", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const word = "abcdefghij";
  const { search: ask, searched } = desktop();
  const search = latestOnly(ask);
  const { found, setText, dispose } = createRoot((dispose) => {
    const [text, setText] = createSignal("");
    const found = createMemo(() => (text() ? search(text()) : "nothing"));
    return { found, setText, dispose };
  });
  const pass = async () => {
    t.mock.timers.tick(100);
    await settle();
  };
  await settle();
  // Slower than the pause of the search box, so every letter asks for its own search.
  for (let letter = 1; letter <= word.length; letter++) {
    setText(word.slice(0, letter));
    await settle();
    await pass();
    await pass();
  }
  for (let passed = 0; passed < 30; passed++) await pass();
  assert.deepEqual(searched, ["a", "abcde", word]);
  assert.equal(found(), `found ${word}`);
  dispose();
});

test("each call is made at once, and a replaced one settles with the newer answer", async () => {
  const { ask, made, asked } = calls();
  const answers = [ask("a"), ask("ab"), ask("abc")];
  assert.deepEqual(asked(), ["a", "ab", "abc"]);
  made[0].resolve(1);
  made[1].reject(new Error("replaced"));
  await settle();
  made[2].resolve(3);
  assert.deepEqual(await Promise.all(answers), [1, 3, 3]);
});

test("the newest call fails, with those that wait for it", async () => {
  const { ask, made } = calls();
  const answers = [ask("a"), ask("ab")];
  made[0].reject(new Error("replaced"));
  await settle();
  made[1].reject(new Error("no"));
  for (const answer of answers) await assert.rejects(answer, /no/);
  const next = ask("abc");
  made[2].resolve(3);
  assert.equal(await next, 3);
});

test("the same call is made again, for data that changed meanwhile", async () => {
  const { ask, made, asked } = calls();
  void ask("a");
  const again = ask("a");
  made[0].resolve("before");
  assert.deepEqual(asked(), ["a", "a"]);
  made[1].resolve("after");
  assert.equal(await again, "after");
});
