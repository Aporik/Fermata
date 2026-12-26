import assert from "node:assert/strict";
import test from "node:test";
import { createRoot, flush } from "solid-js";

const { createPlaylistChoices } = await import("./playlist-choices.ts");

const settle = async () => {
  await new Promise((resolve) => setImmediate(resolve));
  flush();
};

const playlist = (id) => ({ id, name: `${id} name`, videos: 1, image: null });

/** A promise with its settlers. */
function later() {
  let resolve, reject;
  const promise = new Promise((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

/** Choices of `linked` whose saved lists and reads answer when a test settles them. */
function follow(linked) {
  const saved = new Map();
  const reads = new Map();
  const asked = [];
  const source = {
    savedChannelPlaylists: (source) => saved.set(source.id, later()).get(source.id).promise,
    channelPlaylists: (source) => {
      asked.push(source.id);
      return reads.set(source.id, later()).get(source.id).promise;
    },
    channelPlaylistImage: (id, image) => `${id}?v=${image}`,
  };
  const choices = createRoot(() =>
    createPlaylistChoices({
      source: () => source,
      linked: () => linked.map((id) => ({ provider: "youtube", id })),
    }),
  );
  const names = () => choices.list().map((choice) => choice.id);
  return { choices, saved, reads, asked, names };
}

test("a saved list shows until the read lands, and a late one changes nothing", async () => {
  const { choices, saved, reads, names } = follow(["UCa"]);
  choices.load();
  flush();
  assert.equal(choices.loading(), true);
  saved.get("UCa").resolve([playlist("PLold")]);
  await settle();
  assert.deepEqual(names(), ["PLold"]);
  assert.equal(choices.loading(), false);

  reads.get("UCa").resolve([playlist("PLnew")]);
  await settle();
  assert.deepEqual(names(), ["PLnew"]);

  const { choices: other, saved: late, reads: first } = follow(["UCa"]);
  other.load();
  first.get("UCa").resolve([playlist("PLnew")]);
  await settle();
  late.get("UCa").resolve([playlist("PLold")]);
  await settle();
  assert.deepEqual(
    other.list().map((choice) => choice.id),
    ["PLnew"],
  );
});

test("a failed read keeps the saved list, says why, and reads again when asked", async () => {
  const { choices, saved, reads, asked, names } = follow(["UCa", "UCb"]);
  choices.load();
  saved.get("UCa").resolve([playlist("PLshared"), playlist("PLa")]);
  saved.get("UCb").resolve(null);
  reads.get("UCa").reject(new Error("YouTube is limiting requests"));
  await settle();
  assert.deepEqual(names(), ["PLshared", "PLa"]);
  assert.equal(choices.error()?.error.message, "YouTube is limiting requests");
  // The other channel still reads, and shows nothing yet.
  assert.equal(choices.loading(), true);

  reads.get("UCb").resolve([playlist("PLb"), playlist("PLshared")]);
  await settle();
  // A playlist that two channels list shows once, in the first channel's place.
  assert.deepEqual(names(), ["PLshared", "PLa", "PLb"]);
  assert.equal(choices.loading(), false);

  choices.load();
  flush();
  assert.deepEqual(asked, ["UCa", "UCb", "UCa"]);
  assert.equal(choices.error(), undefined);
  reads.get("UCa").resolve([playlist("PLa")]);
  await settle();
  assert.deepEqual(names(), ["PLa", "PLb", "PLshared"]);
  choices.load();
  assert.deepEqual(asked, ["UCa", "UCb", "UCa"], "a read that landed is not repeated");
});

test("a saved empty list still shows the read as running", async () => {
  const { choices, saved, reads } = follow(["UCa"]);
  choices.load();
  saved.get("UCa").resolve([]);
  await settle();
  assert.equal(choices.loading(), true);
  reads.get("UCa").resolve([]);
  await settle();
  assert.equal(choices.loading(), false);
});

test("an image is named by its version", () => {
  const { choices } = follow([]);
  assert.equal(choices.image(playlist("PLa")), undefined);
  assert.equal(choices.image({ ...playlist("PLa"), image: "abc" }), "PLa?v=abc");
});
