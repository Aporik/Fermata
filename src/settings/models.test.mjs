import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createRoot, flush } from "solid-js";

// The app's modules name their imports without extensions, as the bundler resolves them.
registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (error) {
      if (!specifier.startsWith(".")) throw error;
      return next(`${specifier}.ts`, context);
    }
  },
});
const { API, createModels } = await import("./models.ts");

/** A PC that translates through its API connection. */
function pc() {
  let selected = true;
  let connected = true;
  const source = {
    languageModels: async () => ({
      models: [],
      selected: null,
      api: connected ? { selected } : null,
    }),
    chooseLanguageModel: async () => void (selected = false),
    chooseLanguageApi: async () => void (selected = true),
    forgetApi: async () => void (connected = false),
  };
  return createRoot((dispose) => ({ dispose, source, models: createModels(() => source) }));
}

test("a change shows once it settled", async () => {
  const { dispose, source, models } = pc();
  flush();
  const api = () => models.reading.value().api;
  await models.settled();
  await models.refresh();
  flush();
  assert.equal(api().selected, true);

  void models.choose("local");
  await models.settled();
  flush();
  assert.equal(api().selected, false);

  void models.choose(API);
  await models.settled();
  flush();
  assert.equal(api().selected, true);

  await source.forgetApi();
  void models.refresh();
  await models.settled();
  flush();
  assert.equal(api(), null);
  dispose();
});

test("a change that fails keeps the next one", async () => {
  const { dispose, source, models } = pc();
  flush();
  source.chooseLanguageApi = async () => {
    throw new Error("no");
  };
  void models.choose(API);
  void models.choose("local");
  await models.settled();
  flush();
  assert.equal(models.reading.value().api.selected, false);
  dispose();
});
