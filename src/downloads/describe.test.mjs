import assert from "node:assert/strict";
import test from "node:test";
import { promotionProgress } from "./describe.ts";

test("promotion reports the current yt-dlp part, including bytes without a total", () => {
  const saving = (size) =>
    promotionProgress({
      state: "saving",
      version: "post_live",
      status: { state: "downloading", part: "video", received: 1_230_000_000, size },
    });
  assert.deepEqual(saving(2_470_000_000), { label: "다시보기 다운로드 중 · 영상", value: 49 });
  assert.deepEqual(saving(null), { label: "다시보기 다운로드 중 · 영상 1230.0 MB", value: null });
  assert.equal(saving(1_200_000_000).value, 100);
});

test("promotion drops byte progress outside the transfer", () => {
  const progress = (state) =>
    promotionProgress({ state, version: "vod", status: { state: "preparing" } });
  assert.deepEqual(progress("saving"), { label: "VOD 다운로드 중", value: null });
  assert.deepEqual(
    promotionProgress({ state: "saving", version: "vod", status: { state: "processing" } }),
    { label: "VOD 파일 처리 중", value: null },
  );
  assert.deepEqual(progress("comparing"), { label: "VOD 비교 중", value: null });
  assert.deepEqual(progress("applying"), { label: "VOD 적용 중", value: null });
});
