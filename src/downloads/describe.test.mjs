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
const { describePromotion, modelNeeds } = await import("./describe.ts");
const { stepOf } = await import("./step.ts");

test("promotion reports the current yt-dlp part, including bytes without a total", () => {
  const saving = (size) =>
    describePromotion({
      state: "saving",
      version: "post_live",
      status: { state: "downloading", part: "video", received: 1_230_000_000, size },
    });
  assert.equal(saving(2_470_000_000), "다시보기 다운로드 중 · 영상 49%");
  assert.equal(saving(null), "다시보기 다운로드 중 · 영상 1230.0 MB");
  assert.equal(saving(1_200_000_000), "다시보기 다운로드 중 · 영상 100%");
});

test("promotion drops byte progress outside the transfer", () => {
  const progress = (state) =>
    describePromotion({ state, version: "vod", status: { state: "preparing" } });
  assert.equal(progress("saving"), "VOD 다운로드 중");
  assert.equal(
    describePromotion({ state: "saving", version: "vod", status: { state: "processing" } }),
    "VOD 파일 처리 중",
  );
  assert.equal(progress("comparing"), "다시보기 정리 중");
  assert.equal(progress("applying"), "다시보기 정리 중");
});

const downloading = { state: "downloading", part: "video", received: 10, size: 40 };
const saving = { state: "saving", version: "post_live", status: downloading };

test("one step follows a save from the press through its recording to the replay", () => {
  const recording = { state: "recording", delay: null, gaps: [], part: 1 };
  const press = stepOf({ save: { state: "queued" } });
  assert.deepEqual([press.from, press.status, press.label], ["save", "queued", "다운로드 대기 중"]);
  const captured = stepOf({
    recording,
    promotion: { state: "waiting" },
    save: { state: "queued" },
  });
  assert.deepEqual([captured.from, captured.status], ["recording", "recording"]);
  const waits = stepOf({ recording: undefined, promotion: { state: "waiting" } });
  assert.deepEqual([waits.status, waits.label], ["queued", "다시보기 대기 중"]);
  const gaveUp = stepOf({ promotion: { state: "replayFailed", error: "HTTP Error 503" } });
  assert.deepEqual(
    [gaveUp.status, gaveUp.label, gaveUp.detail],
    ["failed", "다시보기 다운로드 실패", "HTTP Error 503"],
  );
  const replay = stepOf({ promotion: saving });
  assert.deepEqual(
    [replay.status, replay.label],
    ["downloading", "다시보기 다운로드 중 · 영상 25%"],
  );
  assert.equal(stepOf({}), undefined);
});

test("a promotion hides the saves and recordings that it goes on from", () => {
  for (const state of ["queued", "failed"])
    assert.equal(stepOf({ promotion: { state: "waiting" }, save: { state } }).from, "promotion");
  const broken = { state: "ended", ended: "failed", versions: 1, unfinalized: 0 };
  assert.equal(stepOf({ recording: broken, promotion: saving }).from, "promotion");
  assert.equal(stepOf({ recording: broken }).status, "failed");
  // A save that ran before the promotion began still shows its transfer.
  for (const state of ["waiting", "replayFailed"])
    assert.equal(stepOf({ promotion: { state }, save: downloading }).from, "save");
});

test("a save that waits says so in its status and its label", () => {
  const retrying = stepOf({
    save: { state: "retrying", reason: "transient", detail: "", at: null },
  });
  assert.deepEqual(
    [retrying.status, retrying.label],
    ["queued", "다운로드하지 못했어요 · 재시도 대기 중"],
  );
});

test("a save that the Archive did not take says why where Windows did", () => {
  const failed = (detail) => stepOf({ save: { state: "failed", reason: "storage", detail } }).label;
  assert.match(
    failed("There is not enough space on the disk. (os error 112)"),
    /남은 공간이 없어요/,
  );
  assert.equal(failed("something else"), "아카이브에 저장하지 못했어요");
});

test("a model that this PC cannot run names the GPU it needs", () => {
  const model = { size: 5_145_531_232, memory: 5_300_000_000 };
  assert.equal(modelNeeds({ ...model, lacks: null }), "5.15 GB · 메모리 5.3 GB");
  assert.equal(modelNeeds({ ...model, lacks: 8_000_000_000 }), "5.15 GB · GPU 메모리 8 GB 필요");
});
