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

/** A PC whose summaries run through the API connection that both purposes share. */
function pc() {
  const chosen = { summary: true, translation: false };
  let connected = true;
  const source = {
    languageModels: async (purpose) => ({
      models: [],
      selected: null,
      api: connected
        ? { selected: chosen[purpose], used: chosen.summary || chosen.translation }
        : null,
    }),
    chooseLanguageModel: async (purpose) => void (chosen[purpose] = false),
    chooseLanguageApi: async (purpose) => void (chosen[purpose] = true),
    forgetApi: async () => void (connected = false),
  };
  return createRoot((dispose) => ({ dispose, source, models: createModels(() => source) }));
}

test("a change for one purpose shows in the other once it settled", async () => {
  const { dispose, source, models } = pc();
  flush();
  const api = () => models.translation.reading.value().api;
  await models.summary.settled();
  await models.summary.refresh();
  flush();
  assert.equal(api().used, true);

  void models.summary.choose("local");
  await models.translation.settled();
  flush();
  assert.equal(api().used, false);

  void models.summary.choose(API);
  await models.translation.settled();
  flush();
  assert.equal(api().used, true);

  await source.forgetApi();
  void models.summary.refresh();
  await models.translation.settled();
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
  void models.translation.choose(API);
  void models.summary.choose("local");
  await models.translation.settled();
  flush();
  assert.equal(models.translation.reading.value().api.used, false);
  dispose();
});
