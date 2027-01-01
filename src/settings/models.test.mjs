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
const { API, createModels, createSpeechModels } = await import("./models.ts");
const { toControl } = await import("./target.ts");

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

test("the speech model shows each state after the change that leads to it", async () => {
  let state = { kind: "absent" };
  const source = {
    speechModel: async () => ({ name: "speech", size: 1, memory: 1, state }),
    downloadSpeechModel: async () =>
      void (state = { kind: "downloading", retrying: false, percent: null }),
    cancelSpeechModel: async () => void (state = { kind: "absent" }),
    removeSpeechModel: async () => {
      throw new Error("in use");
    },
  };
  const { dispose, models } = createRoot((dispose) => ({
    dispose,
    models: createSpeechModels(() => source),
  }));
  flush();
  await new Promise(setImmediate);
  flush();
  const shown = () => models.reading.value().state.kind;
  assert.equal(shown(), "absent");

  await models.download();
  flush();
  assert.equal(shown(), "downloading");
  await models.cancel();
  flush();
  assert.equal(shown(), "absent");

  state = { kind: "installed" };
  // A change that fails still shows how the model stands.
  await models.remove();
  flush();
  assert.equal(shown(), "installed");
  dispose();
});

test("the way to the speech model opens the category that lists it", () => {
  assert.deepEqual(toControl("setting-speech-model"), {
    category: "tools",
    control: "setting-speech-model",
  });
});
