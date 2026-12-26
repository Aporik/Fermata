import { Channel, convertFileSrc } from "@tauri-apps/api/core";
import type { AccountSource } from "../account/source";
import { ChannelsApp } from "../channels/channels-app";
import type { ChannelsSource } from "../channels/source";
import type { PlansSource } from "../downloads/plans";
import type { DownloadsSource } from "../downloads/source";
import type { ImportSource } from "../import/import-source";
import type { LibrarySource } from "../library/source";
import type { LiveSource } from "../live/source";
import { appendNote, type MemorySource } from "../memory/source";
import { FirstRun } from "../onboarding/first-run";
import type { ArchiveSource } from "../onboarding/source";
import type { OrganizeSource } from "../organize/source";
import { lengthOf } from "../player/setlists/source";
import type { TranslationSource } from "../player/translation/source";
import type { YtDlpSource } from "../settings/source";
import { ConfirmDialog } from "../ui/components/dialog";
import { ToastHost } from "../ui/components/toast";
import { type FrameSource, WindowFrame } from "../ui/layout/window-frame";
import { mount } from "../ui/mount";
import { commands, type EntryStatus, type Found, type PlayerEvent, type Turn } from "./bindings";
import { QuitDialog } from "./quit-dialog";

/** The command as a source takes it, where it resolves to nothing instead of `null`. */
function done<A extends unknown[]>(command: (...args: A) => Promise<null>) {
  return async (...args: A): Promise<void> => {
    await command(...args);
  };
}

/** Opens an event channel of its own for every listener. */
function follow<T>(subscribe: (channel: Channel<T>) => Promise<null> | Promise<void>) {
  return async (listener: (event: T) => void): Promise<void> => {
    const channel = new Channel<T>();
    channel.onmessage = listener;
    await subscribe(channel);
  };
}

const source: ImportSource = {
  library: commands.importLibrary,
  pick: commands.pickImportSources,
  plan: (paths, onFound) => {
    const channel = new Channel<Found>();
    channel.onmessage = onFound;
    return commands.planImport(paths, channel);
  },
  start: (plan, onStatus) => {
    const channel = new Channel<EntryStatus>();
    channel.onmessage = onStatus;
    return commands.startImport(plan, channel);
  },
  cancel: done(commands.cancelImport),
  open: done(commands.openItem),
};

/** Hands what one event channel brings to every listener, and opens it for the first of them. */
function shared<T>(subscribe: (channel: Channel<T>) => Promise<null>) {
  const listeners = new Set<(event: T) => void>();
  let opened: Promise<null> | undefined;
  return (listener: (event: T) => void) => {
    listeners.add(listener);
    opened ??= (() => {
      const channel = new Channel<T>();
      channel.onmessage = (event) => {
        for (const notify of listeners) notify(event);
      };
      return subscribe(channel).catch((error: unknown) => {
        opened = undefined;
        throw error;
      });
    })();
    return { opened, stop: () => void listeners.delete(listener) };
  };
}

const chatPictures = shared(commands.subscribeChatPictures);

let saving: Promise<unknown> = Promise.resolve();
/** Leaving Watch for Home saves where the video was left, which Home has to show. */
async function positionSaved() {
  // The screen that opens reads before the one that closes saves.
  await Promise.resolve();
  await saving.catch(() => undefined);
}

const channels: ChannelsSource = {
  list: commands.listChannels,
  get: commands.getChannel,
  home: async () => {
    await positionSaved();
    return commands.home();
  },
  homeList: async (list) => {
    await positionSaved();
    return commands.homeList(list);
  },
  find: commands.findYoutubeChannels,
  register: commands.registerChannel,
  remove: done(commands.removeChannel),
  rename: commands.renameChannel,
  linkSource: commands.linkChannelSource,
  refresh: done(commands.refreshChannel),
  setAutomation: commands.setAutomation,
  refreshStatus: commands.refreshStatus,
  subscribeEvents: follow(commands.subscribeChannelEvents),
  thumbnailUrl: (item) =>
    item.hasThumbnail || (item.hasMedia && !item.missingMedia)
      ? convertFileSrc(item.id, "thumb")
      : undefined,
  avatarUrl: ({ id, avatar }) =>
    avatar === null ? undefined : `${convertFileSrc("channel", "thumb")}/${id}?v=${avatar}`,
  player: {
    playable: commands.playableItem,
    mediaUrl: (item, version) => `${convertFileSrc(item, "media")}/${version}`,
    chat: {
      open: commands.openItemChat,
      window: commands.itemChatWindow,
      lines: commands.itemChatLines,
      activity: commands.itemChatActivity,
      live: { last: commands.liveChatLast, after: commands.liveChatAfter },
      online: {
        open: commands.openOnlineChat,
        close: commands.closeOnlineChat,
        replay: { window: commands.onlineChatWindow, lines: commands.onlineChatLines },
        live: { last: commands.onlineLiveChatLast, after: commands.onlineLiveChatAfter },
      },
      pictures: {
        kept: commands.chatPictures,
        listen: (listener) => {
          const { opened, stop } = chatPictures(listener);
          // Pictures kept from now on show when the chat opens again.
          opened.catch(() => undefined);
          return stop;
        },
        url: (channel, file) => `${convertFileSrc("chat", "thumb")}/${channel}/${file}`,
      },
    },
    setlists: {
      view: (item, clock) => commands.itemSetlist(item, clock.on, lengthOf(clock)),
      edit: (item, revision, edit, clock) =>
        commands.editSetlist(item, revision, edit, clock.on, lengthOf(clock)),
      suggest: commands.suggestSongs,
      createSong: commands.createSong,
      refresh: commands.refreshSetlist,
      check: commands.setlistCheck,
    },
    summary: commands.itemSummary,
    transcripts: {
      captions: (item, clock, alone) =>
        commands.originalCaptions(item, clock.on, lengthOf(clock), alone),
      view: (item, clock, shown) => commands.itemTranscript(item, clock.on, lengthOf(clock), shown),
      edit: (item, revision, edit, clock, shown) =>
        commands.editTranscript(item, revision, edit, clock.on, lengthOf(clock), shown),
    },
    collaborators: commands.itemCollaborators,
    earlierDetails: commands.earlierItemDetails,
    open: (item) => source.open(item),
    openLink: async (url) => {
      await commands.openLink({ kind: "site", url });
    },
    savePosition: async (item, seconds) => {
      saving = commands.savePosition(item, seconds);
      await saving;
    },
    gain: commands.versionGain,
    saveScreenshot: async ({ item, version, seconds }, png) =>
      commands.saveScreenshot(item, version, seconds, await base64(png)),
    placeClip: commands.placeClip,
    pickExportFolder: commands.pickExportFolder,
    exportClip: async (item, target, mode, folder, onProgress) => {
      const progress = new Channel<number | null>();
      progress.onmessage = (share) => onProgress(share ?? 0);
      return commands.exportClip(item, target, mode, folder, progress);
    },
    cancelExport: done(commands.cancelExport),
    online: {
      signedIn: async () => {
        const found = await commands.accountStatus();
        return found.status === "signedIn" && found.source === "profile";
      },
      open: async (video, start, title, onEvent) => {
        const events = new Channel<PlayerEvent>();
        events.onmessage = onEvent;
        await commands.openYoutubePlayer(video, start, title, events);
      },
      control: done(commands.controlYoutubePlayer),
      frame: commands.youtubePlayerFrame,
      close: done(commands.closeYoutubePlayer),
      browse: async (video) => {
        await commands.openLink({ kind: "video", video });
      },
    },
  },
  posts: {
    list: commands.channelPosts,
    imageUrl: (post, file) => `${convertFileSrc("post", "thumb")}/${post}/${file}`,
    openImage: done(commands.openPostImage),
    item: commands.youtubeItem,
    open: done(commands.openLink),
  },
};

/** The bytes of `blob` as base64. */
function base64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const url = typeof reader.result === "string" ? reader.result : "";
      resolve(url.slice(url.indexOf(",") + 1));
    };
    reader.onerror = () => reject(reader.error ?? new Error("unreadable"));
    reader.readAsDataURL(blob);
  });
}

/** Minutes east of UTC, where a day of a trend begins. */
const offset = () => -new Date().getTimezoneOffset();

const page = crypto.getRandomValues(new Uint32Array(1))[0] ?? 0;

/** Numbers the calls of a search command, which fails once a newer one arrives. */
function numbered<Asked, Answer>(command: (asked: Asked, turn: Turn) => Promise<Answer>) {
  let number = 0;
  return (asked: Asked) => command(asked, { page, number: ++number });
}

const library: LibrarySource = {
  search: numbered(commands.searchLibrary),
  onAir: commands.libraryOnAir,
  byVideo: commands.youtubeItem,
  tags: commands.libraryTags,
  songs: numbered(commands.searchSongLines),
  transcripts: numbered(commands.searchTranscripts),
  song: (key) => commands.songPage(key, offset()),
  channelSongs: (channel) => commands.channelSongStats(channel, offset()),
  playlists: commands.listPlaylists,
  playlist: commands.getPlaylist,
  open: (item) => source.open(item),
  browsePlaylist: async ({ id }) => {
    await commands.openLink({ kind: "playlist", playlist: id });
  },
  reveal: done(commands.revealItem),
  thumbnailUrl: (item) =>
    item.hasThumbnail || item.media === "saved" ? convertFileSrc(item.id, "thumb") : undefined,
};

const organize: OrganizeSource = {
  userWork: commands.itemUserWork,
  setNotes: commands.setItemNotes,
  setTag: commands.setItemTag,
  saveClip: commands.saveItemClip,
  deleteClip: commands.deleteItemClip,
  hidden: commands.hiddenItems,
  hide: done(commands.hideItems),
  records: commands.myRecords,
  screenshotUrl: (id, size) =>
    `${convertFileSrc("screenshot", "thumb")}/${id}${size === "small" ? "/small" : ""}`,
  revealScreenshot: done(commands.revealScreenshot),
  dragScreenshots: done(commands.dragScreenshots),
  deleteScreenshots: commands.deleteScreenshots,
  // The range is only there to ask again once the clip moved.
  clipUrl: (item, { id, start, end }) =>
    `${convertFileSrc("clip", "thumb")}/${item}/${id}?at=${start}-${end}`,
  tags: commands.libraryTags,
  items: commands.libraryItems,
  collections: commands.listCollections,
  createCollection: commands.createCollection,
  updateCollection: commands.updateCollection,
  deleteCollection: done(commands.deleteCollection),
};

const memory: MemorySource = {
  overview: (channel) => commands.channelMemoryOverview(channel, offset()),
  streams: (channel, period) => commands.channelMemoryStreams(channel, period, offset()),
  detail: (item) => commands.itemMemoryDetail(item, offset()),
  context: commands.itemMemoryContext,
  search: (channel, query, filter) =>
    commands.searchChannelMemory(channel, query, filter, offset()),
  summarizeSearch: (channel, query, filter) =>
    commands.summarizeMemorySearch(channel, query, filter, offset()),
  cancelRag: commands.cancelMemoryRag,
  moments: (channel, filter) => commands.channelMemoryMoments(channel, filter, offset()),
  termAppearances: (channel, term, filter) =>
    commands.channelMemoryTermAppearances(channel, term, filter, offset()),
  index: done(commands.indexChannelMemory),
  cancelIndexing: commands.cancelMemoryIndexing,
  fetchCaptions: done(commands.fetchChannelMemoryCaptions),
  cancelCaptionFetch: commands.cancelMemoryCaptionFetch,
  prepareModel: commands.prepareEmbeddingModel,
  retryModel: commands.retryEmbeddingModel,
  appendNote: (item, line) => appendNote(organize, item, line),
  playable: (item) => channels.player.playable(item),
  mediaUrl: (item, version) => channels.player.mediaUrl(item, version),
};

const archive: ArchiveSource = {
  status: commands.archiveStatus,
  pick: commands.pickArchiveFolder,
  choose: commands.chooseArchive,
  reopen: commands.reopenArchive,
  connection: commands.archiveConnection,
  relocate: done(commands.relocateArchive),
};

const downloads: DownloadsSource = {
  itemResults: commands.itemResults,
  singingInputs: commands.singingInputs,
  analyzeSinging: done(commands.analyzeSinging),
  singingJobs: commands.singingJobs,
  cancelSinging: done(commands.cancelSinging),
  dismissSinging: done(commands.dismissSinging),
  automaticDetection: commands.automaticDetection,
  setAutomaticDetection: done(commands.setAutomaticDetection),
  transcribe: done(commands.transcribe),
  transcriptJobs: commands.transcriptJobs,
  cancelTranscript: done(commands.cancelTranscript),
  dismissTranscripts: done(commands.dismissTranscripts),
  automaticTranscription: commands.automaticTranscription,
  setAutomaticTranscription: done(commands.setAutomaticTranscription),
  summarize: done(commands.summarize),
  summaryJobs: commands.summaryJobs,
  cancelSummary: done(commands.cancelSummary),
  dismissSummaries: done(commands.dismissSummaries),
  automaticSummary: commands.automaticSummary,
  setAutomaticSummary: done(commands.setAutomaticSummary),
  languageModels: commands.languageModels,
  chooseLanguageModel: done(commands.chooseLanguageModel),
  chooseLanguageApi: done(commands.chooseLanguageApi),
  connectLanguageApi: commands.connectLanguageApi,
  stopApiCheck: done(commands.stopApiCheck),
  forgetApi: done(commands.forgetApi),
  save: done(commands.saveItem),
  saveChat: done(commands.saveChat),
  cancel: done(commands.cancelSave),
  cancelChat: done(commands.cancelChat),
  running: commands.runningSaves,
  // In one turn, so states that arrive together draw once.
  subscribe: (listener) =>
    follow(commands.subscribeDownloadEvents)((events) => {
      for (const event of events) listener(event);
    }),
  promotions: commands.runningPromotions,
  subscribePromotions: follow(commands.subscribePromotionEvents),
};

const translation: TranslationSource = {
  modes: commands.watchModes,
  setCaptionMode: done(commands.setCaptionMode),
  setChatMode: done(commands.setChatMode),
  subscribe: follow(commands.subscribeTranslation),
  prepare: commands.prepareTranslation,
  retry: done(commands.retryTranslation),
  captions: (item, clock, alone) =>
    commands.translatedCaptions(item, clock.on, lengthOf(clock), alone),
  wantCaptions: commands.wantCaptions,
  chat: (item, index, from, to) =>
    index === null
      ? commands.translatedLiveChat(item, from, to)
      : commands.translatedChat(item, index, from, to),
  wantChat: commands.wantChat,
};

const live: LiveSource = {
  recordings: commands.liveRecordings,
  subscribe: follow(commands.subscribeLiveEvents),
  trash: commands.listTrash,
  deleteMedia: commands.deleteMedia,
  restore: done(commands.restoreVersion),
  deleteTrash: done(commands.deleteTrash),
};

const plans: PlansSource = {
  plan: commands.downloadPlan,
  setRules: commands.setRules,
  preview: commands.previewCondition,
  savedChannelPlaylists: commands.savedChannelPlaylists,
  channelPlaylists: commands.channelPlaylists,
  channelPlaylistImage: (id, image) =>
    `${convertFileSrc("channel-playlist", "thumb")}/${id}?v=${image}`,
  startBatches: commands.startBatches,
  stopBatch: commands.stopBatch,
  removeBatch: commands.removeBatch,
};

const ytDlpSource: YtDlpSource = {
  status: commands.ytDlpStatus,
  check: commands.checkYtDlp,
  setChannel: commands.setYtDlpChannel,
  rollBack: commands.rollBackYtDlp,
  openRelease: done(commands.openYtDlpRelease),
  subscribe: follow(commands.subscribeYtDlpEvents),
};

// One channel serves every subscriber, so revisiting the screen adds no listener in the app.
const accounts = shared(commands.subscribeAccountEvents);

const account: AccountSource = {
  status: commands.accountStatus,
  subscribe: async (listener) => {
    const { opened, stop } = accounts(listener);
    try {
      await opened;
    } catch (error) {
      stop();
      throw error;
    }
    return stop;
  },
  signIn: done(commands.signIn),
  importFile: commands.importCookieFile,
  signOut: done(commands.signOut),
  check: commands.checkAccount,
  channels: commands.listYoutubeChannels,
  choose: done(commands.chooseYoutubeChannel),
};

const frame: FrameSource = {
  minimize: commands.minimizeWindow,
  toggleMaximize: commands.toggleMaximizeWindow,
  close: commands.closeWindow,
  drag: commands.dragWindow,
  maximized: commands.windowMaximized,
  coverScreen: commands.coverScreen,
};

mount(() => (
  <WindowFrame value={frame}>
    <FirstRun source={archive} account={account} channels={channels} plans={plans}>
      <ChannelsApp
        channels={channels}
        imports={source}
        library={library}
        downloads={downloads}
        plans={plans}
        memory={memory}
        ytDlpSource={ytDlpSource}
        live={live}
        openLogs={done(commands.openLogFolder)}
        account={account}
        organize={organize}
        translation={translation}
      />
    </FirstRun>
    <ConfirmDialog />
    <QuitDialog subscribe={follow(commands.subscribeQuitRequests)} quit={done(commands.quitApp)} />
    <ToastHost />
  </WindowFrame>
));
