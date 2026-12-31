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
const { modelNeeds } = await import("./describe.ts");
const { saveBadge } = await import("./badge.ts");
const { itemBadge, stepOf } = await import("./step.ts");

const labels = (statuses, what) => statuses.map((status) => saveBadge(status, what)?.label);

test("a download counts once, and names only the steps a person knows", () => {
  const media = (received, size) => ({ state: "downloading", part: "video", received, size });
  assert.deepEqual(
    labels([
      { state: "queued" },
      { state: "preparing" },
      { state: "downloading", part: "captions", received: 9, size: 10 },
      media(0, 200),
      media(77, 200),
      media(210, 200),
      media(77, null),
      { state: "processing" },
      { state: "publishing" },
      { state: "done" },
    ]),
    [
      "대기 중",
      "준비 중",
      "준비 중",
      "0%",
      "38%",
      "100%",
      "다운로드 중",
      "마무리 중",
      "마무리 중",
      undefined,
    ],
  );
  assert.equal(saveBadge(media(77, 200)).progress, 38);
  assert.equal(saveBadge({ state: "processing" }).progress, null);
});

test("a chat replay names itself, and one that is not there did not fail", () => {
  assert.deepEqual(
    labels(
      [
        { state: "queued" },
        { state: "preparing" },
        { state: "chat", reached: 62, length: 100 },
        { state: "chat", reached: 120, length: 100 },
        { state: "chat", reached: 62, length: null },
        { state: "failed", reason: "chatNetwork", detail: "" },
        { state: "failed", reason: "noChatReplay", detail: "" },
      ],
      "채팅",
    ),
    [
      "채팅 대기 중",
      "채팅 준비 중",
      "채팅 62%",
      "채팅 99%",
      "채팅 다운로드 중",
      "채팅 실패",
      "채팅 없음",
    ],
  );
  assert.equal(
    saveBadge({ state: "failed", reason: "noChatReplay", detail: "" }, "채팅").status,
    "absent",
  );
});

test("a chat never hides a missing file or says that a saved video needs a sign-in", () => {
  const chat = { state: "blocked", reason: "signInRequired", detail: "" };
  const badge = (missing, save) =>
    itemBadge(
      { chat: () => chat, promotion: () => undefined, status: () => save },
      { recording: () => undefined },
      "1",
      missing,
    );
  assert.equal(badge(false).label, "채팅 로그인 필요");
  assert.equal(badge(false).detail, "로그인해야 채팅을 다운로드할 수 있어요");
  assert.equal(badge(true).status, "fileMissing");
  assert.equal(badge(true, { state: "queued" }).status, "queued");
});

test("a promotion names the version that it saves", () => {
  const badge = (version, status) => stepOf({ promotion: { state: "saving", version, status } });
  assert.equal(badge("vod", { state: "preparing" }).label, "VOD 준비 중");
  assert.equal(badge("vod", { state: "processing" }).label, "VOD 마무리 중");
  for (const state of ["comparing", "applying"])
    assert.equal(stepOf({ promotion: { state, version: "vod" } }).label, "다시보기 정리 중");
});

test("a badge says why a recording or a save is not whole", () => {
  const gaps = [{ from: 12, to: 62 }];
  assert.equal(
    stepOf({ recording: { state: "recording", delay: 12, gaps } }).detail,
    "방송 시작 12초 뒤 녹화 시작 · 빠진 방송 구간 0:12–1:02",
  );
  assert.equal(
    stepOf({ recording: { state: "recording", delay: null, gaps: [] } }).detail,
    undefined,
  );
  assert.equal(
    stepOf({ recording: { state: "missed", reason: "private" } }).detail,
    "방송이 비공개로 바뀌었어요",
  );
  const blocked = (reason) => stepOf({ save: { state: "blocked", reason, detail: "" } });
  assert.deepEqual(
    [blocked("signInRequired").status, blocked("signInRequired").detail],
    ["signInNeeded", "로그인해야 볼 수 있는 영상이에요"],
  );
  assert.equal(blocked("expired").status, "signInExpired");
});

const downloading = { state: "downloading", part: "video", received: 10, size: 40 };
const saving = { state: "saving", version: "post_live", status: downloading };

test("one step follows a save from the press through its recording to the replay", () => {
  const recording = { state: "recording", delay: null, gaps: [], part: 1 };
  const press = stepOf({ save: { state: "queued" } });
  assert.deepEqual([press.from, press.status, press.label], ["save", "queued", "대기 중"]);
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
    ["failed", "다시보기 실패", "HTTP Error 503"],
  );
  const replay = stepOf({ promotion: saving });
  assert.deepEqual([replay.status, replay.label], ["downloading", "다시보기 25%"]);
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

test("a save that waits says so, and why in its detail", () => {
  const retrying = stepOf({
    save: { state: "retrying", reason: "transient", detail: "", at: null },
  });
  assert.deepEqual(
    [retrying.status, retrying.label, retrying.detail],
    ["queued", "재시도 대기", "다운로드하지 못했어요 · 재시도 대기 중"],
  );
});

test("a save that the Archive did not take says why where Windows did", () => {
  const failed = (detail) =>
    stepOf({ save: { state: "failed", reason: "storage", detail } }).detail;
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
