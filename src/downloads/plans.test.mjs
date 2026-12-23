import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";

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
const { describeCondition, sourceLabel } = await import("./plans.ts");
const { channelFixtures } = await import("../channels/fixture.ts");

const youtube = (id) => ({ provider: "youtube", id });
const link = (id, name, handle = null) => ({ source: youtube(id), name, handle });
const labels = (linked) => linked.map(({ source }) => sourceLabel(source.id, linked));

test("the fixture's linked channels show names, and the ID of the one without a name", async () => {
  const plans = await channelFixtures.channels().plans.list();
  const { sources } = plans.find((plan) => plan.id === "studio");
  assert.deepEqual(labels(sources), [
    "달빛 작업실",
    "달빛 라디오 (@moonradio)",
    "달빛 라디오 (@moonclips)",
    sources[3].source.id,
  ]);
});

test("channels of one name differ by the ID where the handle does not tell them apart", () => {
  assert.deepEqual(labels([link("UC1", "A", "@a"), link("UC2", "A")]), ["A (@a)", "A (UC2)"]);
  assert.deepEqual(labels([link("UC1", "A", "@a"), link("UC2", "A", "@a")]), [
    "A (UC1)",
    "A (UC2)",
  ]);
  assert.deepEqual(labels([link("UC1", null), link("UC2", null)]), ["UC1", "UC2"]);
});

test("a condition of one channel names it, or shows the ID of one no longer linked", () => {
  const linked = [link("UC1", "A"), link("UC2", "B")];
  const describe = (...ids) =>
    describeCondition({ sources: ids.map(youtube), kinds: ["live"], words: [] }, linked);
  assert.equal(describe("UC2"), "라이브 · B");
  assert.equal(describe("UC3"), "라이브 · UC3");
  assert.equal(describe("UC1", "UC2"), "라이브 · 채널 2개");
});
