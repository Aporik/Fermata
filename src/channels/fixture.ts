import type {
  ChannelDetail,
  ChannelItemView,
  ChannelSummary,
  EarlierDetails,
  HomeItem,
  HomeList,
  LinkedSourceDto,
  ProgramDto,
  Published,
  ScanEventDto,
  SourceId,
} from "../desktop/bindings";
import { longPlans, plansFixture } from "../downloads/plans-fixture";
import { chatFixture } from "../player/chat/fixture";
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

function artwork(index: number) {
  const hue = (208 + index * 43) % 360;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="480" height="270" viewBox="0 0 480 270">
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
/** Two channels of one name, and one whose name no scan has read yet. */
const linked: LinkedSourceDto[] = [
  { source: youtube("moonstudio"), name: "달빛 작업실", handle: "@moonstudio" },
  { source: youtube("moonradio"), name: "달빛 라디오", handle: "@moonradio" },
  { source: youtube("moonclips"), name: "달빛 라디오", handle: "@moonclips" },
  { source: youtube("moonarchive"), name: null, handle: null },
];
const longTitle =
  "【 歌枠 ｜ KARAOKE 】신청곡으로 이어 부르는 겨울밤 라이브 전곡 다시보기 (Winter Acoustic Relay) #달빛작업실";
/** Longer than a row of the download dialog. */
const longNamed: LinkedSourceDto = {
  source: youtube("moonlong"),
  name: "달빛 작업실 다시보기 저장소 ／ Moonlight Studio Archive Ch.【별하늘 가상극장 5기생 공식 채널】",
  handle: "@moonlong",
};
const tagged: Record<string, string[]> = {
  0: ["singing", "chat"],
  1: ["cover"],
  5: ["chat", "라디오"],
};
function sample(index: number): ChannelItemView {
  const [title, published] = examples[index];
  // 0 records, 2 waits to record, and 3 is live without a recording.
  const airing = index === 0 || index === 3 ? "live" : index === 2 ? "upcoming" : null;
  return {
    id: String(index),
    title,
    published,
    source: { provider: "youtube", id: `video${index}`.padEnd(11, "_") },
    durationSeconds: airing ? null : index >= 7 ? 28 : 1850 + index * 391,
    hasMedia: index === 1 || index === 4 || index === 5 || index === 6,
    missingMedia: index === 4,
    hasThumbnail: true,
    airing,
    // 5 is a past stream.
    tab: index >= 7 ? "shorts" : [0, 2, 3, 5].includes(index) ? "live" : "videos",
    // 1 is also a collaboration.
    members: index === 1 || index === 5,
    collaboration: index === 1 || index === 3,
    watched: index === 1 ? 35 : null,
  };
}
const avatars: Record<string, string> = { studio: "4", walk: "2" };
function summary(channel: ChannelDetail): ChannelSummary {
  const { id, name, sources, subscribed } = channel;
  return { id, name, sources, subscribed, avatar: avatars[id] ?? null };
}
function fixture(mode: "inline" | "scanning" | "empty" | "long") {
  const links = mode === "long" ? [...linked, longNamed] : linked;
  const transcripts = transcriptFixture();
  const primary: ChannelDetail = {
    id: "studio",
    name: "달빛 작업실",
    subscribed: true,
    sources: links.map(({ source }) => source),
    items:
      mode === "long"
        ? Array.from({ length: 960 }, (_, i) => ({
            ...sample(i % examples.length),
            ...(i === 4 && { title: longTitle }),
            id: String(i),
          }))
        : examples.map((_, i) => sample(i)),
    tags: tagged,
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
            tags: {},
          },
          {
            id: "local",
            name: "공연 기록",
            subscribed: false,
            sources: [],
            items: [],
            tags: {},
          },
        ];
  /** `now` and later days back, as saved items go by them. */
  const daysAgo = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString();
  const row = (index: number, more: Partial<HomeItem> = {}): HomeItem => ({
    channel: primary.id,
    channelName: primary.name,
    item: primary.items[index],
    secondsLeft: null,
    savedAt: null,
    ...more,
  });
  const lists = (): Record<HomeList, HomeItem[]> => {
    if (mode === "empty") return { unfinished: [], new: [], saved: [] };
    const saved = primary.items.flatMap(({ hasMedia, missingMedia, tab }, index) =>
      hasMedia && !missingMedia && tab !== "shorts"
        ? [row(index, { savedAt: index % 7 === 6 ? null : daysAgo(index / 4) })]
        : [],
    );
    return {
      unfinished: [row(1, { secondsLeft: 1457 })],
      new: primary.items.slice(0, mode === "long" ? 40 : 4).map((_, index) => row(index)),
      saved: saved.sort((a, b) => (b.savedAt ?? "").localeCompare(a.savedAt ?? "")),
    };
  };
  let automation = false;
  let emit: (event: ScanEventDto) => void;
  const active = new Set<string>();
  const names = new Map(links.map((link) => [link.source.id, link]));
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
        created,
        updated: 0,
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
    home: async () => {
      const { unfinished, new: found, saved } = lists();
      const airing = found.filter(({ item }) => item.airing);
      return {
        airing: airing.sort((a, b) => (a.item.airing ?? "").localeCompare(b.item.airing ?? "")),
        unfinished,
        new: found.filter(({ item }) => !item.airing),
        saved: saved.slice(0, 15),
      };
    },
    homeList: async (list) => lists()[list],
    find: async (input) => {
      await new Promise((resolve) => setTimeout(resolve, 400));
      const candidate = (handle: string, name: string, index: number, subscribers: number) => {
        const source = youtube(handle);
        const registered = owner(source);
        return {
          source,
          name,
          handle: "@" + handle,
          subscribers,
          avatarDataUrl: artwork(index),
          owner: registered
            ? { id: registered.id, name: registered.name, registered: registered.subscribed }
            : null,
        };
      };
      const key = input
        .replace(/^https?:\/\/(www\.)?youtube\.com\/(channel\/)?/i, "")
        .split(/[/?#]/)[0];
      if (key.startsWith("@"))
        return [candidate(key.slice(1).toLowerCase(), "겨울 음악실", 2, 48_200)];
      if (/^UC[\w-]{22}$/.test(key)) return [candidate(key.slice(2, 12), "겨울 음악실", 2, 48_200)];
      if (input.includes("없는")) return [];
      return [
        candidate("moonstudio", "달빛 작업실", 0, 1_240_000),
        candidate("winterroom", `${input} 음악실`, 2, 48_200),
        candidate("winterroomclips", `${input} 음악실 클립`, 4, 870),
      ];
    },
    register: async (name, link) => {
      const source = link?.source;
      const kept = source && owner(source);
      if (link?.name) names.set(link.source.id, link);
      if (kept?.subscribed) throw new Error("이미 연결된 채널이에요.");
      if (kept) {
        Object.assign(kept, { name, subscribed: true });
        scan(kept, true);
        return summary(kept);
      }
      const channel: ChannelDetail = {
        id: "new-" + channels.length,
        name,
        subscribed: !!source,
        sources: source ? [source] : [],
        items: [],
        tags: {},
      };
      channels.push(channel);
      if (source) scan(channel, true);
      return summary(channel);
    },
    remove: async (id) => {
      find(id).subscribed = false;
    },
    rename: async (id, name) => {
      const channel = find(id);
      channel.name = name;
      return summary(channel);
    },
    linkSource: async (id, link) => {
      const { source } = link;
      if (owner(source)) throw new Error("이미 연결된 채널이에요.");
      names.set(source.id, link);
      const channel = find(id);
      channel.sources = [...channel.sources, source];
      channel.subscribed = true;
      scan(channel, true);
      return summary(channel);
    },
    refresh: async (id, full) => scan(find(id), full),
    refreshStatus: async () => ({ automation, active: [...active] }),
    setAutomation: async (value) => (automation = value),
    subscribeEvents: async (listener) => {
      emit = listener;
    },
    thumbnailUrl: (item) => artwork(Number(item.id)),
    avatarUrl: ({ avatar }) => (avatar === null ? undefined : artwork(Number(avatar))),
    player: {
      // The preview has no file, so the video reports that it cannot play. 0 plays online while it
      // is recorded.
      playable: async (item) => {
        const channel = channels[0];
        const found = channel?.items.find((candidate) => candidate.id === item);
        return {
          title: found?.title ?? "",
          version: item === "0" ? null : "preview",
          media: item === "0" ? "metadataOnly" : "saved",
          video: true,
          seekable: true,
          channel: channel ? { id: channel.id, name: channel.name } : null,
          published: found?.published ?? null,
          description: item === "0" || item === "5" ? description : null,
          program: item === "5" ? gapped : null,
          resume: null,
          youtube: found?.source?.id ?? null,
          duration: null,
          broadcast: found?.tab === "live",
        };
      },
      mediaUrl: () => "",
      chat: chatFixture(),
      setlists: setlistFixture(),
      transcripts,
      summary: (item) => transcripts.summary(item),
      collaborators: async (item) =>
        item === "0" || item === "5" ? ["유키 노아", "Sora Ch. 하늘색 작업실"] : [],
      earlierDetails: async (item) => (item === "0" || item === "5" ? earlier : []),
      open: async () => {},
      openLink: async () => {},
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
        frame: async () => {
          throw new Error("no window");
        },
        close: async () => {},
        browse: async () => {},
      },
    },
    posts: postsFixture(),
  };
  return {
    channels: source,
    plans: plansFixture(
      () => channels,
      fixturePosts,
      (source) => names.get(source.id) ?? { source, name: null, handle: null },
      mode === "long" ? [longPlans(primary.id, longNamed.source)] : [],
    ),
    initialChannel: channels[0]?.id,
  };
}
const earlier: EarlierDetails[] = [
  {
    until: "2026-12-16T12:04:00Z",
    title: "겨울밤 작업실 라이브 · 첫눈이 내리던 날",
    description: `${description}\n\n신청곡은 채팅으로 받아요.`,
  },
  { until: "2026-12-14T09:30:00Z", title: "[예고] 겨울밤 작업실 라이브", description: null },
];
export const channelFixtures: Record<string, () => ReturnType<typeof fixture>> = {
  channels: () => fixture("inline"),
  downloads: () => fixture("inline"),
  // As long as the longest channel in real use.
  "channels-long": () => fixture("long"),
  "channels-scanning": () => fixture("scanning"),
  "records-long": () => fixture("inline"),
  "records-empty": () => fixture("inline"),
  "channels-empty": () => fixture("empty"),
};
