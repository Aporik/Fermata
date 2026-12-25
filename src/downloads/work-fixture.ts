import type {
  DownloadEventDto,
  DownloadStatusDto,
  FailureReason,
  ItemId,
  LibraryItem,
  PromotionDto,
  RecordingDto,
  SingingJob,
  SummaryJob,
  TranscriptJob,
} from "../desktop/bindings";
import { liveFixture } from "../live/fixture";
import type { LiveSource } from "../live/source";
import { organizeFixture } from "../organize/fixture";
import type { OrganizeSource } from "../organize/source";
import { artwork } from "../preview/artwork";
import { downloadsFixture } from "./fixture";
import type { DownloadsSource } from "./source";
import { stresses } from "./stress-fixture";

/** What Downloads shows with `?variant=downloads&scene=<scene>`. */
const scenes = [
  "busy",
  "failure",
  "long",
  "idle",
  "empty",
  "loading",
  "error",
  "worst",
  "one",
  "many",
] as const;
type Scene = (typeof scenes)[number];

const channels = { studio: "달빛 작업실", walk: "산책하는 오후", stage: "공연 기록" };

const named: [ItemId, keyof typeof channels, string, number | null][] = [
  ["rec", "studio", "겨울밤 작업실 라이브 · 첫눈이 내리던 날", null],
  ["promo", "studio", "한강에서 만난 늦가을", 7424],
  ["save", "walk", "오후의 피아노 연습실 · 손이 풀릴 때까지 치는 세 시간", 10_920],
  ["radio", "studio", "새벽 라디오 · 청취자 사연 모음", 4436],
  ["talk", "studio", "주말 잡담 방송", 9380],
  ["wait", "studio", "신곡 녹음 일지 #04", null],
  ["replay", "stage", "소극장 공연 리허설", 6120],
  ["vlog", "walk", "골목 산책 브이로그", 1284],
  ["member", "stage", "멤버십 전용 앙코르 실황", 5210],
  ["member2", "stage", "멤버십 전용 리허설 뒷이야기", 2410],
  ["member3", "stage", "멤버십 감사 방송", 6400],
  ["solo", "stage", "첫 단독 공연 실황", 8120],
  ["quiz", "studio", "퀴즈로 듣는 겨울 노래", 5030],
  ["gone", "walk", "비 오는 날 창가에서", 940],
  ["drums", "stage", "드럼 연습 기록 #21", 1830],
  ["cover", "studio", "커버곡 모음 · 겨울 편", 3310],
  ["cook", "walk", "따뜻한 수프 끓이기", 1520],
  ["old", "walk", "지난 겨울 산책", 2210],
  ["cut", "stage", "비 오는 날의 야외 공연", 3900],
  ["mic", "studio", "마이크 테스트", 28],
];
const places = ["소극장", "야외무대", "연습실", "라디오 스튜디오", "작은 카페"];

const videos = new Map<ItemId, LibraryItem>();
function hold(id: ItemId, channel: keyof typeof channels, title: string, seconds: number | null) {
  videos.set(id, {
    id,
    title,
    channel,
    channelName: channels[channel],
    source: { provider: "youtube", id: id.padEnd(11, "_") },
    published: { precision: "day", on: "2026-12-16" },
    durationSeconds: seconds,
    media: "metadataOnly",
    hasThumbnail: true,
    broadcast: seconds === null || seconds > 4000,
    watched: null,
  });
}
for (const video of named) hold(...video);
for (let index = 0; index < 240; index++)
  hold(
    `batch${index}`,
    index % 7 === 3 ? "walk" : "stage",
    `공연 기록 #${312 - index} · ${places[index % places.length]}`,
    2200 + ((index * 337) % 5200),
  );
const seeds = new Map([...videos.keys()].map((id, index) => [id, index + 1]));

const at = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString();

const failed = (reason: FailureReason): DownloadStatusDto => ({
  state: "failed",
  reason,
  detail: `ERROR: [youtube] ${reason}`,
  quality: { kind: "best" },
});

/** Job lists that move on by themselves, so that every state of Downloads can be tried. */
export function workFixture(asked: string | null) {
  const scene: Scene = scenes.find((name) => name === asked) ?? "busy";
  const saves = new Map<ItemId, DownloadStatusDto>();
  const chats = new Map<ItemId, DownloadStatusDto>();
  const ended: DownloadEventDto[] = [];
  const promotions = new Map<ItemId, PromotionDto["state"]>();
  const recordings = new Map<ItemId, RecordingDto["state"]>();
  const singing = new Map<ItemId, SingingJob>();
  const transcripts = new Map<ItemId, TranscriptJob>();
  const summaries = new Map<ItemId, SummaryJob>();
  let prefetch: number | null = null;
  let emit: (event: DownloadEventDto) => void = () => {};
  let emitPromotion: (event: PromotionDto) => void = () => {};
  let emitRecording: (event: RecordingDto) => void = () => {};

  const length = (item: ItemId) => videos.get(item)?.durationSeconds ?? null;
  const sing = (item: ItemId, stage: SingingJob["stage"]) =>
    singing.set(item, { item, version: null, duration: length(item), stage });
  const write = (item: ItemId, stage: TranscriptJob["stage"]) =>
    transcripts.set(item, { item, stage });
  const sum = (item: ItemId, stage: SummaryJob["stage"]) =>
    summaries.set(item, { item, regenerate: false, stage });
  const queue = (count: number) => {
    for (let index = 0; index < count; index++) saves.set(`batch${index}`, { state: "queued" });
  };
  const end = (item: ItemId, chat: boolean, status: DownloadStatusDto) =>
    ended.push({ item, chat, status });

  if (scene === "busy" || scene === "long" || scene === "error") {
    recordings.set("rec", {
      state: "recording",
      started: at(-42),
      delay: 12,
      part: 2,
      bytes: 1_200_000_000,
      gaps: [{ from: 1810, to: 1846 }],
      signedIn: false,
    });
    recordings.set("wait", { state: "waiting", next: at(20), said: "upcoming" });
    const wait = videos.get("wait");
    if (wait) wait.published = { precision: "exact", at: at(22) };
    promotions.set("promo", {
      state: "saving",
      version: "post_live",
      status: { state: "downloading", part: "video", received: 1.037e9, size: 2.47e9 },
    });
    promotions.set("replay", { state: "waiting" });
    saves.set("save", { state: "downloading", part: "video", received: 2.61e9, size: 3.92e9 });
    saves.set("vlog", { state: "retrying", reason: "limited", detail: "HTTP 429", at: at(35) });
    saves.set("member", { state: "blocked", reason: "signInRequired", detail: "members only" });
    chats.set("radio", { state: "chat", reached: 2530, length: 4436 });
    end("radio", false, { state: "done" });
    write("radio", { state: "queued" });
    sing("talk", { state: "done", songs: 2 });
    write("talk", { state: "running", seconds: 4120, total: 9380 });
    sum("talk", { state: "queued" });
    write("quiz", { state: "done", segments: 842 });
    sum("quiz", { state: "failed", failure: "model", problem: "key" });
    end("drums", false, { state: "cancelled", quality: { kind: "height", height: 1080 } });
    end("mic", false, { state: "done" });
    end("cook", false, { state: "done" });
    end("cover", false, { state: "done" });
    sing("cover", { state: "done", songs: 9 });
    write("cover", { state: "cancelled" });
    prefetch = 34;
    queue(scene === "long" ? 240 : 22);
  }
  if (scene === "failure") {
    for (const item of ["member", "member2", "member3"])
      saves.set(item, { state: "blocked", reason: "expired", detail: "cookies expired" });
    saves.set("solo", failed("storage"));
    saves.set("gone", failed("unavailable"));
    saves.set("old", failed("outdated"));
    saves.set("save", { state: "downloading", part: "audio", received: 0.11e9, size: 0.19e9 });
    promotions.set("replay", {
      state: "replayFailed",
      error: "ERROR: [youtube] HTTP Error 503: Service Unavailable",
    });
    recordings.set("cut", { state: "ended", ended: "failed", versions: 1, unfinalized: 1 });
    end("radio", false, { state: "done" });
    chats.set("radio", failed("chatNetwork"));
    end("cook", false, { state: "done" });
    chats.set("cook", failed("noChatReplay"));
    write("talk", { state: "failed", failure: "decode" });
    sing("quiz", { state: "failed", failure: "download" });
    write("quiz", { state: "running", seconds: 610, total: 5030 });
    sum("mic", { state: "failed", failure: "model", problem: "unpaid" });
    sing("cover", { state: "running", seconds: 1420 });
    queue(3);
  }
  if (scene === "idle") {
    for (const item of ["cook", "talk", "promo", "mic", "cover", "vlog", "radio"])
      end(item, false, { state: "done" });
    end("radio", true, { state: "done" });
    sing("radio", { state: "done", songs: 0 });
    write("radio", { state: "done", segments: 1204 });
    sum("radio", { state: "done", sentences: 24 });
    sing("cover", { state: "done", songs: 9 });
    end("drums", false, { state: "cancelled", quality: { kind: "best" } });
  }

  if (scene === "worst" || scene === "one" || scene === "many") {
    const stress = stresses[scene]();
    for (const video of stress.videos) {
      videos.set(video.id, video);
      seeds.set(video.id, seeds.size + 1);
    }
    for (const [item, state] of stress.recordings) recordings.set(item, state);
    for (const [item, state] of stress.promotions) promotions.set(item, state);
    for (const [item, status] of stress.saves) saves.set(item, status);
    for (const [item, status] of stress.chats) chats.set(item, status);
    ended.push(...stress.ended);
    for (const [item, stage] of stress.singing) sing(item, stage);
    for (const [item, stage] of stress.transcripts) write(item, stage);
    for (const [item, stage] of stress.summaries) sum(item, stage);
    prefetch = stress.prefetch;
  }

  function report(item: ItemId, chat: boolean, status: DownloadStatusDto) {
    const list = chat ? chats : saves;
    if (status.state === "done" || status.state === "cancelled") list.delete(item);
    else list.set(item, status);
    emit({ item, chat, status });
  }
  /** Video, then sound, then the files, then the chat of a broadcast. */
  function advance(item: ItemId, status: DownloadStatusDto) {
    if (status.state === "preparing")
      report(item, false, { state: "downloading", part: "video", received: 0, size: 2.4e7 });
    else if (status.state === "downloading" && status.size) {
      const received = status.received + 4_100_000;
      if (received < status.size) report(item, false, { ...status, received });
      else if (status.part === "video")
        report(item, false, { ...status, part: "audio", received: 0, size: status.size / 20 });
      else report(item, false, { state: "processing" });
    } else if (status.state === "processing") report(item, false, { state: "publishing" });
    else if (status.state === "publishing") {
      const video = videos.get(item);
      if (video) video.media = "saved";
      report(item, false, { state: "done" });
      if (video?.broadcast) report(item, true, { state: "chat", reached: 0, length: length(item) });
    }
  }
  function tick() {
    const saving = [...saves].filter(
      ([, { state }]) => state !== "queued" && state !== "retrying" && state !== "blocked",
    );
    for (const [item, status] of saving) advance(item, status);
    if (!saving.some(([, { state }]) => state !== "failed")) {
      const next = [...saves].find(([, { state }]) => state === "queued");
      if (next) report(next[0], false, { state: "preparing" });
    }
    for (const [item, status] of chats)
      if (status.state === "chat" && status.length && status.reached < status.length) {
        const reached = status.reached + 6;
        report(item, true, reached < status.length ? { ...status, reached } : { state: "done" });
      }
    for (const [item, state] of promotions)
      if (state.state === "saving" && state.status.state === "downloading") {
        const status = { ...state.status, received: state.status.received + 2_300_000 };
        promotions.set(item, { ...state, status });
        emitPromotion({ item, state: { ...state, status } });
      }
    for (const { stage } of [...singing.values(), ...transcripts.values()])
      if (stage.state === "running") stage.seconds = (stage.seconds ?? 0) + 5;
    if (prefetch !== null) prefetch = prefetch < 100 ? prefetch + 0.25 : null;
  }
  if (scene !== "loading") window.setInterval(tick, 500);

  const never = new Promise<never>(() => {});
  const read = async <T>(answer: T): Promise<T> =>
    scene === "loading" ? never : structuredClone(answer);
  const later = (run: () => void) => window.setTimeout(run, 1500);
  const downloads: DownloadsSource = {
    ...downloadsFixture(),
    singingJobs: () =>
      read({ prefetch: prefetch && Math.floor(prefetch), jobs: [...singing.values()] }),
    transcriptJobs: async () => {
      if (scene === "error") throw new Error("Fixture failure");
      return read([...transcripts.values()]);
    },
    summaryJobs: () => read([...summaries.values()]),
    analyzeSinging: async (item) => {
      sing(item, { state: "queued" });
      later(() => sing(item, { state: "running", seconds: 0 }));
    },
    transcribe: async (item) => {
      write(item, { state: "queued" });
      later(() => write(item, { state: "running", seconds: 0, total: length(item) }));
    },
    summarize: async (item) => {
      sum(item, { state: "preparing" });
      later(() => sum(item, { state: "segments", done: 1, total: 6 }));
    },
    cancelSinging: async (item) => void sing(item, { state: "cancelled" }),
    cancelTranscript: async (item) => void write(item, { state: "cancelled" }),
    cancelSummary: async (item) => void sum(item, { state: "cancelled" }),
    dismissSinging: async (items) => items.forEach((item) => singing.delete(item)),
    dismissTranscripts: async (items) => items.forEach((item) => transcripts.delete(item)),
    dismissSummaries: async (items) => items.forEach((item) => summaries.delete(item)),
    save: async (item) => void saves.set(item, { state: "queued" }),
    saveChat: async (item) =>
      void later(() => report(item, true, { state: "chat", reached: 0, length: length(item) })),
    cancel: async (item) => {
      recordings.delete(item);
      emitRecording({ item, state: { state: "cancelled" } });
      report(item, false, { state: "cancelled", quality: { kind: "best" } });
    },
    cancelChat: async (item) => report(item, true, { state: "cancelled", quality: null }),
    running: () =>
      read([
        ...[...saves].map(([item, status]) => ({ item, chat: false, status })),
        ...[...chats].map(([item, status]) => ({ item, chat: true, status })),
      ]),
    subscribe: async (listener) => {
      emit = listener;
      ended.forEach(listener);
    },
    promotions: () => read([...promotions].map(([item, state]) => ({ item, state }))),
    subscribePromotions: async (listener) => {
      emitPromotion = listener;
    },
  };
  const live: LiveSource = {
    ...liveFixture(),
    recordings: () => read([...recordings].map(([item, state]) => ({ item, state }))),
    subscribe: async (listener) => {
      emitRecording = listener;
    },
  };
  const organize: OrganizeSource = {
    ...organizeFixture(),
    items: (ids) => read(ids.flatMap((id) => videos.get(id) ?? [])),
  };
  const library = {
    thumbnailUrl: ({ id, hasThumbnail }: LibraryItem) =>
      hasThumbnail ? artwork(seeds.get(id) ?? 0) : undefined,
  };
  return { downloads, live, organize, library };
}
