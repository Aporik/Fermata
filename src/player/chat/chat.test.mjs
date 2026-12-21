import assert from "node:assert/strict";
import test from "node:test";
import { broadcastMs, secondsAt } from "./clock.ts";
import { splitEmoji } from "./emoji.ts";
import { noticeInKorean } from "./notice.ts";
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

test("YouTube's membership sentences read in Korean, and other words stay", () => {
  assert.equal(noticeInKorean("Member for 14 months"), "회원 가입 기간: 14개월");
  assert.equal(noticeInKorean("Member for 1 year"), "회원 가입 기간: 12개월");
  assert.equal(noticeInKorean("Welcome to Club!"), "Club에 오신 것을 환영합니다");
  assert.equal(
    noticeInKorean("Sent 5 Some Channel gift memberships"),
    "Some Channel 멤버십 선물 5개를 보냄",
  );
  assert.equal(noticeInKorean("Sent 1 gift membership"), "멤버십 선물 1개를 보냄");
  assert.equal(noticeInKorean("Gifted 5 memberships"), "멤버십 선물 5개를 보냄");
  assert.equal(
    noticeInKorean("received a gift membership by Fan"),
    "Fan님에게 멤버십을 선물받았습니다",
  );
  assert.equal(noticeInKorean("メンバー歴 6 か月"), "メンバー歴 6 か月");
});

test("each emoji stands apart from the text, and plain symbols stay in it", () => {
  assert.deepEqual(splitEmoji("hi 👋🏽!"), ["hi ", "👋🏽", "!"]);
  assert.deepEqual(splitEmoji("👨‍👩‍👧🇰🇷"), ["", "👨‍👩‍👧", "", "🇰🇷", ""]);
  assert.deepEqual(splitEmoji("✌🏻🕵🏻‍♂️"), ["", "✌🏻", "", "🕵🏻‍♂️", ""]);
  assert.deepEqual(splitEmoji("❤\u200D🔥"), ["", "❤\u200D🔥", ""]);
  assert.deepEqual(splitEmoji("❤️1️⃣"), ["", "❤️", "", "1️⃣", ""]);
  assert.deepEqual(splitEmoji("© 12 ↔"), ["© 12 ↔"]);
});
