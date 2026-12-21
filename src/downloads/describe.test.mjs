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
const { modelNeeds, promotionProgress } = await import("./describe.ts");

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

test("a model that this PC cannot run names the GPU it needs", () => {
  const model = { size: 5_145_531_232, memory: 5_300_000_000 };
  assert.equal(modelNeeds({ ...model, lacks: null }), "5.15 GB · 메모리 5.3 GB");
  assert.equal(modelNeeds({ ...model, lacks: 8_000_000_000 }), "5.15 GB · GPU 메모리 8 GB 필요");
});
