import type {
  ChannelDetail,
  ChatBadge,
  ChatMessage,
  ChatWindow,
  ChannelItemView,
  ChannelSummary,
  FeedItem,
  ProgramDto,
  Published,
  ScanEventDto,
  SourceId,
} from "../desktop/bindings";
import { plansFixture } from "../downloads/plans-fixture";
import { setlistFixture } from "../player/setlists/fixture";
import { transcriptFixture } from "../player/transcripts/fixture";
import { fixturePosts, postsFixture } from "../posts/fixture";
import type { ChannelsSource } from "./source";

const observed = "2026-12-16T12:15:00Z";
const examples: [string, Published | null][] = [
  ["겨울밤 작업실 라이브 · 첫눈이 내리던 날", { precision: "exact", at: "2026-12-16T12:15:00Z" }],
  ["오후의 피아노 연습실", { precision: "exact", at: "2026-12-16T06:30:00Z" }],
  ["신곡 녹음 일지 #04", { precision: "day", on: "2026-12-16" }],
  ["소극장 공연 리허설", { precision: "approximate", ago: 3, unit: "day", observed }],
  ["한강에서 만난 늦가을", { precision: "approximate", ago: 3, unit: "week", observed }],
  ["새벽 라디오 · 청취자 사연 모음", { precision: "approximate", ago: 2, unit: "month", observed }],
  ["첫 단독 공연 실황", { precision: "approximate", ago: 1, unit: "year", observed }],
  ["30초 만에 듣는 앙코르 #Shorts", null],
  ["마이크 테스트 #Shorts", { precision: "approximate", ago: 0, unit: "unknown", observed }],
];
const description =
  "오늘도 찾아와 주셔서 고마워요.\n앞부분은 신청곡, 뒷부분은 느긋한 이야기로 채웠어요.";
const chatLines: [string, ChatBadge | null, string][] = [
  ["창가자리", null, "안녕하세요!"],
  ["mokuren", null, "こんばんは！"],
  ["따뜻한우유", "member", "오늘도 기다렸어요"],
  ["달빛 작업실", "owner", "다들 어서 오세요. 소리 괜찮나요?"],
  ["느린걸음", null, "소리 딱 좋아요"],
  ["녹음실지기", "moderator", "신청곡은 게시글 댓글로 부탁드려요"],
  ["밤산책", null, "첫 곡부터 벌써 눈물이 나요"],
  ["tsukimi", null, "声がきれい"],
];
const chatMessages: ChatMessage[] = chatLines.map(([author, badge, text], line) => ({
  line,
  id: String(line),
  at: (line - chatLines.length) * 5000,
  author,
  badge,
  runs: [{ kind: "text", text }],
  kind: { kind: "text" },
}));
chatMessages.splice(4, 0, {
  line: 3,
  id: "paid",
  at: chatMessages[3].at,
  author: "종이배",
  badge: null,
  runs: [{ kind: "text", text: "겨울마다 이 방송이 생각나요" }],
  kind: { kind: "paid", amount: "₩10,000" },
});
/** A past stream whose recording started 12:31 in, missed a minute, and ended before the stream. */
const gapped: ProgramDto = {
  length: 3805,
  pieces: [
    [751, 2000, 0],
    [2060, 3700, 1249],
  ].map(([start, end, at]) => ({
    start,
    end,
    version: "preview",
    at,
    sound: null,
    source: "recording",
    broadcast: start,
  })),
};

const chatWindow: ChatWindow = {
  index: 0,
  total: chatLines.length,
  from: 0,
  to: chatLines.length,
  first: chatMessages[0].at,
  last: chatMessages.at(-1)?.at ?? null,
  messages: chatMessages,
};
function artwork(index: number) {
  const hue = (208 + index * 43) % 360;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 480 270">
 <defs><linearGradient id="sky" x2="0" y2="1"><stop stop-color="hsl(${hue},45%,38%)"/><stop offset="1" stop-color="hsl(${hue + 45},70%,87%)"/></linearGradient></defs>
 <rect width="480" height="270" fill="url(#sky)"/>
 <circle cx="${110 + ((index * 47) % 280)}" cy="104" r="54" fill="#fff5dc"/>
 <path fill="hsl(${hue},25%,35%)" d="M0 210L${120 + ((index * 31) % 230)} 108L480 224V270H0Z"/>
 <path fill="hsl(${hue},35%,21%)" d="M0 180Q180 265 480 140V270H0Z"/>
 </svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}
function youtube(handle: string): SourceId {
  return { provider: "youtube", id: "UC" + handle.padEnd(22, "_").slice(0, 22) };
}
function sample(index: number): ChannelItemView {
  const [title, published] = examples[index];
  return {
    id: String(index),
    title,
    published,
    description: null,
    source: { provider: "youtube", id: `video${index}`.padEnd(11, "_") },
    durationSeconds: index >= 7 ? 28 : 1850 + index * 391,
    hasMedia: index === 1 || index === 4 || index === 5 || index === 6,
    missingMedia: index === 4,
    hasThumbnail: true,
    // 0 records, 2 waits to record, and 3 is live without a recording.
    airing: index === 0 || index === 3 ? "live" : index === 2 ? "upcoming" : null,
    // 5 is a past stream.
    broadcast: index === 0 || index === 2 || index === 3 || index === 5,
  };
}
function summary(channel: ChannelDetail): ChannelSummary {
  const { id, name, sources, subscribed, items } = channel;
  return {
    id,
    name,
    sources,
    subscribed,
    itemCount: items.length,
    savedCount: items.filter((item) => item.hasMedia).length,
  };
}
function fixture(mode: "inline" | "scanning" | "empty") {
  const transcripts = transcriptFixture();
  const primary: ChannelDetail = {
    id: "studio",
    name: "달빛 작업실",
    subscribed: true,
    sources: [youtube("moonstudio"), youtube("moonradio")],
    items: examples.map((_, i) => sample(i)),
  };
  const channels: ChannelDetail[] =
    mode === "empty"
      ? []
      : [
          primary,
          {
            id: "walk",
            name: "산책하는 오후",
            subscribed: true,
            sources: [youtube("walk")],
            items: [],
          },
          { id: "local", name: "공연 기록", subscribed: false, sources: [], items: [] },
        ];
  const feed: FeedItem[] =
    mode === "empty"
      ? []
      : [
          { ...primary, item: sample(0) },
          { ...primary, item: sample(1) },
          { ...primary, item: sample(2) },
          { ...primary, item: sample(3) },
        ].map(({ id, name, item }) => ({ channel: id, channelName: name, item }));
  let automation = false;
  let emit: (event: ScanEventDto) => void;
  const active = new Set<string>();
  const find = (id: string) => {
    const channel = channels.find((c) => c.id === id);
    if (!channel) throw new Error("채널을 찾을 수 없어요.");
    return channel;
  };
  const owner = (source: SourceId) =>
    channels.find((c) => c.sources.some((s) => s.id === source.id));
  function scan(channel: ChannelDetail, full: boolean) {
    const source = channel.sources[0];
    if (!source || active.has(channel.id)) return;
    active.add(channel.id);
    const base = { source, channelId: channel.id };
    const partial = mode === "scanning" && channel === primary;
    emit({ ...base, state: "started", full: full || partial || !channel.items.length });
    const progress = (created: number) =>
      emit({
        ...base,
        state: "progress",
        pages: partial ? 4 : 1,
        observed: channel.items.length,
        created,
        updated: 0,
        skipped: 0,
        indexStale: false,
        feedError: partial ? "HTTP 503" : null,
      });
    if (partial) {
      progress(0);
      return;
    }
    window.setTimeout(() => {
      const empty = !channel.items.length;
      if (empty) channel.items = [sample(0), sample(1)];
      progress(empty ? 2 : 0);
      active.delete(channel.id);
      emit({ ...base, state: "finished", continuing: false });
    }, 1200);
  }
  const source: ChannelsSource = {
    list: async () => channels.map(summary),
    get: async (id) => structuredClone(find(id)),
    feed: async () => structuredClone(feed),
    lookup: async (input) => {
      const key = input
        .replace(/^https?:\/\/(www\.)?youtube\.com\/(channel\/)?/i, "")
        .split(/[/?#]/)[0];
      const handle = key.startsWith("@") ? key.slice(1).toLowerCase() : undefined;
      if (!handle && !/^UC[\w-]{22}$/.test(key))
        throw new Error("채널 URL, @핸들 또는 채널 ID를 입력해 주세요.");
      const source: SourceId = handle ? youtube(handle) : { provider: "youtube", id: key };
      const registered = owner(source);
      return {
        source,
        name: handle === "moonstudio" ? "달빛 작업실" : (handle ?? "겨울 음악실"),
        avatarDataUrl: artwork(2),
        handle: handle ? "@" + handle : null,
        alreadyRegistered: registered ? { id: registered.id, name: registered.name } : null,
      };
    },
    register: async (name, source) => {
      if (source && owner(source)) throw new Error("이미 연결된 소스예요.");
      const channel: ChannelDetail = {
        id: "new-" + channels.length,
        name,
        subscribed: !!source,
        sources: source ? [source] : [],
        items: [],
      };
      channels.push(channel);
      if (source) scan(channel, true);
      return summary(channel);
    },
    rename: async (id, name) => {
      const channel = find(id);
      channel.name = name;
      return summary(channel);
    },
    linkSource: async (id, source) => {
      if (owner(source)) throw new Error("이미 연결된 소스예요.");
      const channel = find(id);
      channel.sources = [...channel.sources, source];
      channel.subscribed = true;
      scan(channel, true);
      return summary(channel);
    },
    refresh: async (id, full) => scan(find(id), full),
    refreshStatus: async () => ({ automation, active: [...active], discoveryRequests: 0 }),
    setAutomation: async (value) => (automation = value),
    subscribeEvents: async (listener) => {
      emit = listener;
    },
    thumbnailUrl: (item) => artwork(Number(item.id)),
    openItem: async () => {
      throw new Error("미리보기에서는 실제 파일을 열 수 없어요.");
    },
    player: {
      // The preview has no file, so the video reports that it cannot play.
      playable: async (item) => {
        const channel = channels[0];
        const found = channel?.items.find((candidate) => candidate.id === item);
        return {
          title: found?.title ?? "",
          version: "preview",
          video: true,
          seekable: true,
          channel: channel ? { id: channel.id, name: channel.name } : null,
          published: found?.published ?? null,
          description: item === "0" || item === "5" ? description : null,
          program: item === "5" ? gapped : null,
          resume: null,
          youtube: null,
          duration: null,
        };
      },
      mediaUrl: () => "",
      chat: {
        // Only the live item has chat, all of it before the start, where the preview stays.
        open: async (item) => (item === "0" ? { map: [] } : null),
        window: async () => chatWindow,
        lines: async () => ({ ...chatWindow, from: chatWindow.to, messages: [] }),
      },
      setlists: setlistFixture(),
      transcripts,
      summary: (item) => transcripts.summary(item),
      open: async () => {},
      savePosition: async () => {},
      gain: async () => 1,
      saveScreenshot: async () => {
        throw new Error("미리보기에서는 스크린샷을 저장하지 않아요.");
      },
      // The first clip of an item lies where only another version holds it.
      placeClip: async (_, clip) =>
        clip === "clip1"
          ? { version: "alone", start: 2, end: 55 }
          : { version: null, start: 754, end: 1012 },
      pickExportFolder: async () => null,
      exportClip: async () => ({ kind: "cancelled" }),
      cancelExport: async () => {},
      online: {
        signedIn: async () => false,
        open: async () => {
          throw new Error("미리보기에는 로그인한 계정이 없어요.");
        },
        control: async () => {},
        close: async () => {},
      },
    },
    posts: postsFixture(artwork),
  };
  return {
    channels: source,
    plans: plansFixture(() => channels, fixturePosts),
    initialChannel: channels[0]?.id,
  };
}
export const channelFixtures: Record<string, () => ReturnType<typeof fixture>> = {
  channels: () => fixture("inline"),
  downloads: () => fixture("inline"),
  "channels-scanning": () => fixture("scanning"),
  "records-long": () => fixture("inline"),
  "records-empty": () => fixture("inline"),
  "channels-empty": () => fixture("empty"),
};
