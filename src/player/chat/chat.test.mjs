import assert from "node:assert/strict";
import test from "node:test";
import { broadcastMs, secondsAt } from "./clock.ts";
import { pace } from "./pace.ts";

test("broadcast time leads back to the place on the bar, and a cut to where playback goes on", () => {
  // The bar holds 0-60 s of the broadcast, then goes on from 100 s.
  const map = [
    { at: 0, broadcast: 0 },
    { at: 60_000, broadcast: 100_000 },
  ];
  assert.equal(secondsAt(map, 30_000), 30);
  assert.equal(secondsAt(map, 80_000), 60);
  assert.equal(secondsAt(map, 110_000), 70);
  assert.equal(broadcastMs(map, secondsAt(map, 110_000)), 110_000);
  // A recording that began late holds nothing before its start.
  assert.equal(secondsAt([{ at: 0, broadcast: 750_000 }], 10_000), 0);
  assert.equal(secondsAt([], 12_500), 12.5);
  // A stream that has run for months saturates the clock, which tells no place.
  assert.equal(secondsAt([{ at: 0, broadcast: 9_000_000_000 }], 2 ** 31 - 1), Infinity);
});

test("a batch of live chat shows as far apart as it was sent, before the next is due", () => {
  assert.deepEqual(pace([1000, 3000, 9000], 10_000), [0, 2000, 8000]);
  assert.deepEqual(pace([1000, 3000, 9000], 4_000), [0, 1000, 4000]);
  // Messages keep the order they arrived in.
  assert.deepEqual(pace([5000, 1000, 6000], 10_000), [4000, 4000, 5000]);
  assert.deepEqual(pace([7000, 7000], 10_000), [0, 0]);
  assert.deepEqual(pace([0, 60_000], 10_000), [0, 0]);
});
