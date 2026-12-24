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

test("typing a word of ten letters searches three times and shows the last", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const word = "abcdefghij";
  const searched = [];
  let running = 0;
  let most = 0;
  // Each search takes a second, on a library of many videos.
  const search = latestOnly((text) => {
    searched.push(text);
    most = Math.max(most, ++running);
    return new Promise((resolve) =>
      setTimeout(() => {
        running--;
        resolve(`found ${text}`);
      }, 1000),
    );
  });
  const { found, setText, dispose } = createRoot((dispose) => {
    const [text, setText] = createSignal("");
    const found = createMemo(() => (text() ? search(text()) : "nothing"));
    return { found, setText, dispose };
  });
  await settle();
  // Slower than the pause of the search box, so every letter asks for its own search.
  for (let letter = 1; letter <= word.length; letter++) {
    setText(word.slice(0, letter));
    await settle();
    for (let passed = 0; passed < 200; passed += 100) {
      t.mock.timers.tick(100);
      await settle();
    }
  }
  for (let passed = 0; running > 0 && passed < 20_000; passed += 100) {
    t.mock.timers.tick(100);
    await settle();
  }
  assert.deepEqual(searched, ["a", "abcde", word]);
  assert.equal(most, 1);
  assert.equal(found(), `found ${word}`);
  dispose();
});

test("a replaced call settles with the newer answer", async () => {
  const { ask, made, asked } = calls();
  const answers = [ask("a"), ask("ab"), ask("abc")];
  assert.deepEqual(asked(), ["a"]);
  made[0].resolve(1);
  await settle();
  assert.deepEqual(asked(), ["a", "abc"]);
  made[1].resolve(3);
  assert.deepEqual(await Promise.all(answers), [1, 3, 3]);
});

test("a failed call fails alone", async () => {
  const { ask, made, asked } = calls();
  const first = assert.rejects(ask("a"), /no/);
  const second = ask("ab");
  made[0].reject(new Error("no"));
  await first;
  await settle();
  made[1].resolve(2);
  assert.equal(await second, 2);
  const third = assert.rejects(ask("abc"), /no/);
  made[2].reject(new Error("no"));
  await third;
  void ask("abcd");
  assert.deepEqual(asked(), ["a", "ab", "abc", "abcd"]);
});

test("the same call is asked again, for data that changed meanwhile", async () => {
  const { ask, made, asked } = calls();
  void ask("a");
  const again = ask("a");
  made[0].resolve("before");
  await settle();
  assert.deepEqual(asked(), ["a", "a"]);
  made[1].resolve("after");
  assert.equal(await again, "after");
});
