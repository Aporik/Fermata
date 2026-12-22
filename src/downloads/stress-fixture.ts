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

/** What a scene of Downloads starts from. Every title, channel and message is made up. */
interface Stress {
  videos: LibraryItem[];
  recordings: [ItemId, RecordingDto["state"]][];
  promotions: [ItemId, PromotionDto["state"]][];
  saves: [ItemId, DownloadStatusDto][];
  chats: [ItemId, DownloadStatusDto][];
  ended: DownloadEventDto[];
  singing: [ItemId, SingingJob["stage"]][];
  transcripts: [ItemId, TranscriptJob["stage"]][];
  summaries: [ItemId, SummaryJob["stage"]][];
  prefetch: number | null;
}

const channels = {
  /** Mixed scripts, as an agency writes them. */
  glass: "硝子野みつは ／ Garasuno Mitsuha Ch.【ナナイロ架空局 5期生】",
  /** One Latin word that nothing can break. */
  latin: "TheMidnightGlassworksKaraokeArchiveOfficial",
  thai: "ปู่ฟ้า ที่นี่ Phù Thủy Đêm Nhạc",
  arabic: "قناة ليالي الشتاء",
  short: "J",
};

const minute = 60;
const hour = 60 * minute;
/** The longest archive that YouTube keeps is just under 12 hours. */
const longest = 11 * hour + 54 * minute + 32;

const at = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString();

function video(
  id: ItemId,
  channel: keyof typeof channels,
  title: string,
  seconds: number | null,
  facts: Partial<LibraryItem> = {},
): LibraryItem {
  return {
    id,
    title,
    channel,
    channelName: channels[channel],
    source: { provider: "youtube", id: id.padEnd(11, "_") },
    published: { precision: "day", on: "2026-12-16" },
    durationSeconds: seconds,
    media: "metadataOnly",
    hasThumbnail: true,
    broadcast: true,
    watched: null,
    ...facts,
  };
}

const failed = (reason: FailureReason, detail: string): DownloadStatusDto => ({
  state: "failed",
  reason,
  detail,
  quality: { kind: "best" },
});

/** The kind of line that yt-dlp ends with, which Fermata passes on whole. */
const botCheck =
  "[youtube] botcheck000: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication. See  https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp  for how to manually pass cookies. Also see  https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies  for tips on effectively exporting YouTube cookies";
const diskFull =
  "could not write D:\\Archives\\Fermata\\channels\\garasuno-mitsuha\\lives\\2026-12-16_endurance_part_07_[diskfull000]\\media.f571+f251.mkv.part: There is not enough space on the disk. (os error 112)";

/** 40 reconnects of a night on a bad line. */
const gaps = Array.from({ length: 40 }, (_, index) => ({
  from: 900 + index * 1020,
  to: 900 + index * 1020 + 7 + ((index * 37) % 95),
}));

/** One screen where every value is as long, short, large or missing as real use makes it. */
function worst(): Stress {
  return {
    videos: [
      // Exactly the 100 characters that YouTube allows.
      video(
        "allfailed",
        "glass",
        "【 歌枠 ｜ #karaoke 】深夜のアカペラ＆ピアノ弾き語り耐久🎹 100曲歌い切るまで終われません！初見さんも大歓迎です【硝子野みつは ／ ナナイロ架空局】#みつはの夜 #ガラスの歌声 #新人",
        longest,
      ),
      video(
        "diskfull",
        "glass",
        "【 耐久 ｜ ENDURANCE 】ガラス細工職人シミュレーター 全実績を解除するまで寝ない配信【硝子野みつは ／ ナナイロ架空局】part 07",
        9 * hour + 12,
      ),
      // Differs from the one above only in its last character.
      video(
        "outdated",
        "glass",
        "【 耐久 ｜ ENDURANCE 】ガラス細工職人シミュレーター 全実績を解除するまで寝ない配信【硝子野みつは ／ ナナイロ架空局】part 08",
        8 * hour + 47 * minute,
      ),
      video("broken", "latin", "🎂🎉👩🏽‍💻💐", 5 * hour + 3),
      video(
        "botcheck",
        "arabic",
        "بث مباشر: أغاني الشتاء 🎵 (Karaoke Relay)!",
        3 * hour + 2 * minute,
      ),
      video("gone", "short", "歌", null, { hasThumbnail: false, broadcast: false }),
      video(
        "member1",
        "glass",
        "【 メンバー限定 ｜ Members Only 】ここだけの収録裏話とおやすみASMR【硝子野みつは ／ ナナイロ架空局】",
        2 * hour + 11,
      ),
      video(
        "member2",
        "latin",
        "[MEMBERS ONLY] Unarchived Karaoke After-Party, Uncut Edition with Every Encore (No Reuploads Please)",
        4 * hour + 5 * minute,
      ),
      video("member3", "short", "雑談", 47),
      video(
        "record",
        "glass",
        "【 24時間リレー ｜ RELAY 】年越しカウントダウンライブ🎍 全国の書き割りスタジオから生中継【ナナイロ架空局 全員集合】#ナナイロ年越し",
        null,
      ),
      video(
        "promote",
        "latin",
        "&lt;b&gt;重大告知&lt;/b&gt; <b>3D LIVE</b> &amp; **お知らせ**",
        longest,
      ),
      video(
        "huge",
        "glass",
        "#ガラスの夜明け前_三周年記念オリジナル曲リリースパーティー_同時視聴_8K60fps_HDR_フルバージョン完全版",
        longest,
      ),
      video("nosize", "thai", "ปู่ที่ภูเขา ฟ้าใกล้รุ่ง ẤẦỄỘỰ Đêm Nhạc Mùa Đông", 6 * hour),
      video(
        "steps",
        "glass",
        "【 歌ってみた リレー ｜ Singing Relay 】リスナー投票で決まる冬の名曲セットリスト50【硝子野みつは ／ ナナイロ架空局】",
        longest,
      ),
      video("overrun", "short", "【 雑談 】ただいま。", 2 * hour),
      video("speech", "latin", "Q&A", 10 * hour + 31 * minute),
      video(
        "premiere",
        "glass",
        "【 MV ｜ Premiere 】硝子野みつは『夜明けまえのガラス細工とまだ名前のない星座のためのワルツ』Official Music Video (Short Film Ver.)",
        null,
        { broadcast: false, published: { precision: "exact", at: at(3 * 24 * 60 + 9) } },
      ),
      video(
        "scheduled",
        "latin",
        "【 3D ｜ Birthday Live 2026 】硝子野みつは 生誕祭 - Glass Night -",
        null,
        { published: { precision: "exact", at: at(14 * 24 * 60 + 2) } },
      ),
      video(
        "retry",
        "glass",
        "【 新衣装 ｜ New Outfit 】3周年ありがとう！お披露目まで一緒に数えよう【硝子野みつは ／ ナナイロ架空局】",
        null,
      ),
      video("allqueued", "glass", "【 歌枠 】#1", longest),
      video("replay", "thai", "【 朝活 】7 AM", 1),
      video("queued", "short", "【 歌枠 】#2", 90),
      // Imports take the title of the file, for which there is no limit.
      video(
        "imported",
        "latin",
        "2024-12-31 23-59-58 karaoke_relay_vol.12_final_FINAL(2)_edited_1080p60_x265_10bit_opus_jpn_multisub_[archive-copy]_do-not-delete_backup-from-old-drive_硝子野みつは",
        longest,
        { source: null, media: "saved" },
      ),
      video(
        "alldone",
        "glass",
        "【 歌枠 ｜ #karaoke 】しっとり冬バラード縛り❄️ リクエスト募集中【硝子野みつは ／ ナナイロ架空局】",
        longest,
        { media: "saved" },
      ),
      video("nochat", "arabic", "أغنية", 61, { media: "saved" }),
      video("cancelled", "short", "【 作業用 ｜ BGM 】", longest),
    ],
    recordings: [
      ["broken", { state: "ended", ended: "failed", versions: 14, unfinalized: 3 }],
      [
        "record",
        {
          state: "recording",
          started: at(-(longest / 60)),
          delay: 3 * hour + 42 * minute,
          part: 41,
          bytes: 38_600_000_000,
          gaps,
          signedIn: true,
        },
      ],
      ["premiere", { state: "waiting", next: at(3 * 24 * 60 + 7), said: "upcoming" }],
      ["scheduled", { state: "waiting", next: at(14 * 24 * 60), said: "upcoming" }],
    ],
    promotions: [
      [
        "promote",
        {
          state: "saving",
          version: "post_live",
          status: { state: "downloading", part: "video", received: 12.4e9, size: 42.6e9 },
        },
      ],
      ["replay", { state: "waiting" }],
    ],
    saves: [
      [
        "allfailed",
        failed(
          "signInRequired",
          "[youtube] allfailed00: Join this channel to get access to members-only content like this video, and other exclusive perks.",
        ),
      ],
      ["diskfull", failed("storage", diskFull)],
      ["outdated", failed("outdated", "[youtube] outdated000: nsig extraction failed")],
      ["botcheck", failed("botCheck", botCheck)],
      ["gone", failed("unavailable", "[youtube] gone0000000: Video unavailable")],
      ["member1", { state: "blocked", reason: "signInRequired", detail: "members only" }],
      ["member2", { state: "blocked", reason: "expired", detail: "cookies expired" }],
      ["member3", { state: "blocked", reason: "signInRequired", detail: "members only" }],
      ["huge", { state: "downloading", part: "video", received: 11.8e9, size: 118.4e9 }],
      ["nosize", { state: "downloading", part: "video", received: 14.2e9, size: null }],
      ["retry", { state: "retrying", reason: "botCheck", detail: botCheck, at: at(3 * 24 * 60) }],
      ["allqueued", { state: "queued" }],
      ["queued", { state: "queued" }],
    ],
    chats: [
      ["allfailed", { ...failed("chatRejected", "HTTP 400"), quality: null } as DownloadStatusDto],
      // The chat goes on after the video that YouTube cut.
      ["overrun", { state: "chat", reached: 2 * hour + 190, length: 2 * hour }],
      ["allqueued", { state: "queued" }],
      ["promote", { state: "queued" }],
      ["nochat", { ...failed("chatOff", "disabled"), quality: null } as DownloadStatusDto],
    ],
    ended: [
      { item: "cancelled", chat: false, status: { state: "cancelled", quality: { kind: "best" } } },
      ...["overrun", "steps", "speech", "nochat", "alldone"].map((item) => ({
        item,
        chat: false,
        status: { state: "done" } as const,
      })),
      ...["steps", "alldone"].map((item) => ({
        item,
        chat: true,
        status: { state: "done" } as const,
      })),
    ],
    singing: [
      ["allfailed", { state: "failed", failure: "tool" }],
      ["steps", { state: "running", seconds: 10 * hour + 42 * minute + 18 }],
      ["speech", { state: "done", songs: 1 }],
      ["allqueued", { state: "queued" }],
      ["alldone", { state: "done", songs: 128 }],
    ],
    transcripts: [
      ["allfailed", { state: "failed", failure: "storage" }],
      ["record", { state: "queued" }],
      ["steps", { state: "model", retrying: true, percent: null }],
      ["speech", { state: "running", seconds: 10 * hour + 1, total: 10 * hour + 31 * minute }],
      ["allqueued", { state: "queued" }],
      ["alldone", { state: "done", segments: 14_286 }],
      ["imported", { state: "done", segments: 1 }],
    ],
    summaries: [
      ["allfailed", { state: "failed", failure: "model", problem: "busy" }],
      ["steps", { state: "queued" }],
      ["allqueued", { state: "queued" }],
      ["alldone", { state: "done", sentences: 1048 }],
    ],
    prefetch: 99,
  };
}

const nothing: Omit<Stress, "videos"> = {
  recordings: [],
  promotions: [],
  saves: [],
  chats: [],
  ended: [],
  singing: [],
  transcripts: [],
  summaries: [],
  prefetch: null,
};

/** One video with one step. */
const one = (): Stress => ({
  ...nothing,
  videos: [video("only", "short", "歌", 187)],
  saves: [["only", { state: "downloading", part: "video", received: 1, size: 1.8e9 }]],
});

/** A whole channel in the queue after a night on a full disk and with an expired sign-in. */
function many(): Stress {
  const videos: LibraryItem[] = [];
  const saves: Stress["saves"] = [];
  function add(count: number, name: string, status: DownloadStatusDto) {
    for (let index = 0; index < count; index++) {
      const id = `${name}${index}`;
      const title = `【 歌枠 ｜ #karaoke 】毎週金曜の弾き語り定期便【硝子野みつは ／ ナナイロ架空局】第${count - index}夜`;
      videos.push(video(id, index % 5 ? "glass" : "latin", title, 3 * hour + index * 61));
      saves.push([id, status]);
    }
  }
  add(186, "blocked", { state: "blocked", reason: "expired", detail: "cookies expired" });
  add(340, "failed", failed("storage", diskFull));
  add(1, "running", { state: "downloading", part: "video", received: 1.2e9, size: 10.4e9 });
  add(1284, "queued", { state: "queued" });
  const ended: Stress["ended"] = [];
  for (let index = 0; index < 20; index++) {
    const id = `done${index}`;
    videos.push(video(id, "glass", `【 歌枠 】第${index + 1}回`, 3 * hour, { media: "saved" }));
    ended.push({ item: id, chat: false, status: { state: "done" } });
  }
  return { ...nothing, videos, saves, ended };
}

export const stresses = { worst, one, many };
