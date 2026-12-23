import { Channel, convertFileSrc } from "@tauri-apps/api/core";
import type { AccountSource } from "../account/source";
import { ChannelsApp } from "../channels/channels-app";
import type { ChannelsSource } from "../channels/source";
import type { PlansSource } from "../downloads/plans";
import type { DownloadsSource } from "../downloads/source";
import type { ImportSource } from "../import/import-source";
import type { LibrarySource } from "../library/source";
import type { LiveSource } from "../live/source";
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
import {
  commands,
  type DownloadEventDto,
  type EntryStatus,
  type Found,
  type PlayerEvent,
  type PromotionDto,
  type RecordingDto,
  type RunningWorkDto,
  type ScanEventDto,
  type TranslationEvent,
  type YtDlpStatus,
} from "./bindings";
import { QuitDialog } from "./quit-dialog";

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
  cancel: async (batch, entry) => {
    await commands.cancelImport(batch, entry);
  },
  open: async (item) => {
    await commands.openItem(item);
  },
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
  remove: async (id) => {
    await commands.removeChannel(id);
  },
  rename: commands.renameChannel,
  linkSource: commands.linkChannelSource,
  refresh: async (id, full) => {
    await commands.refreshChannel(id, full);
  },
  setAutomation: commands.setAutomation,
  refreshStatus: commands.refreshStatus,
  subscribeEvents: async (listener) => {
    const channel = new Channel<ScanEventDto>();
    channel.onmessage = listener;
    await commands.subscribeChannelEvents(channel);
  },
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
    cancelExport: async (id) => {
      await commands.cancelExport(id);
    },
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
      control: async (command) => {
        await commands.controlYoutubePlayer(command);
      },
      close: async () => {
        await commands.closeYoutubePlayer();
      },
      browse: async (video) => {
        await commands.openLink({ kind: "video", video });
      },
    },
  },
  posts: {
    list: commands.channelPosts,
    imageUrl: (post, file) => `${convertFileSrc("post", "thumb")}/${post}/${file}`,
    openImage: async (post, file) => {
      await commands.openPostImage(post, file);
    },
    item: commands.youtubeItem,
    open: async (link) => {
      await commands.openLink(link);
    },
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

const library: LibrarySource = {
  search: commands.searchLibrary,
  onAir: commands.libraryOnAir,
  byVideo: commands.youtubeItem,
  tags: commands.libraryTags,
  songs: commands.searchSongLines,
  transcripts: commands.searchTranscripts,
  song: (key) => commands.songPage(key, offset()),
  channelSongs: (channel) => commands.channelSongStats(channel, offset()),
  playlists: commands.listPlaylists,
  playlist: commands.getPlaylist,
  open: (item) => source.open(item),
  browsePlaylist: async ({ id }) => {
    await commands.openLink({ kind: "playlist", playlist: id });
  },
  reveal: async (item) => {
    await commands.revealItem(item);
  },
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
  hide: async (items, hidden) => {
    await commands.hideItems(items, hidden);
  },
  records: commands.myRecords,
  screenshotUrl: (id, size) =>
    `${convertFileSrc("screenshot", "thumb")}/${id}${size === "small" ? "/small" : ""}`,
  revealScreenshot: async (id) => {
    await commands.revealScreenshot(id);
  },
  deleteScreenshots: commands.deleteScreenshots,
  // The range is only there to ask again once the clip moved.
  clipUrl: (item, { id, start, end }) =>
    `${convertFileSrc("clip", "thumb")}/${item}/${id}?at=${start}-${end}`,
  tags: commands.libraryTags,
  items: commands.libraryItems,
  collections: commands.listCollections,
  createCollection: commands.createCollection,
  updateCollection: commands.updateCollection,
  deleteCollection: async (id) => {
    await commands.deleteCollection(id);
  },
};

const archive: ArchiveSource = {
  status: commands.archiveStatus,
  pick: commands.pickArchiveFolder,
  choose: commands.chooseArchive,
  reopen: commands.reopenArchive,
  connection: commands.archiveConnection,
  relocate: async (folder) => {
    await commands.relocateArchive(folder);
  },
};

const downloads: DownloadsSource = {
  itemResults: commands.itemResults,
  singingInputs: commands.singingInputs,
  analyzeSinging: async (item, version) => {
    await commands.analyzeSinging(item, version);
  },
  singingJobs: commands.singingJobs,
  cancelSinging: async (item) => {
    await commands.cancelSinging(item);
  },
  dismissSinging: async (items) => {
    await commands.dismissSinging(items);
  },
  automaticDetection: commands.automaticDetection,
  setAutomaticDetection: async (on) => {
    await commands.setAutomaticDetection(on);
  },
  transcribe: async (item) => {
    await commands.transcribe(item);
  },
  transcriptJobs: commands.transcriptJobs,
  cancelTranscript: async (item) => {
    await commands.cancelTranscript(item);
  },
  dismissTranscripts: async (items) => {
    await commands.dismissTranscripts(items);
  },
  automaticTranscription: commands.automaticTranscription,
  setAutomaticTranscription: async (on) => {
    await commands.setAutomaticTranscription(on);
  },
  summarize: async (item, regenerate) => {
    await commands.summarize(item, regenerate);
  },
  summaryJobs: commands.summaryJobs,
  cancelSummary: async (item) => {
    await commands.cancelSummary(item);
  },
  dismissSummaries: async (items) => {
    await commands.dismissSummaries(items);
  },
  automaticSummary: commands.automaticSummary,
  setAutomaticSummary: async (on) => {
    await commands.setAutomaticSummary(on);
  },
  languageModels: commands.languageModels,
  chooseLanguageModel: async (purpose, id) => {
    await commands.chooseLanguageModel(purpose, id);
  },
  chooseLanguageApi: async (purpose) => {
    await commands.chooseLanguageApi(purpose);
  },
  connectLanguageApi: commands.connectLanguageApi,
  stopApiCheck: async () => {
    await commands.stopApiCheck();
  },
  forgetApi: async () => {
    await commands.forgetApi();
  },
  save: async (item, quality) => {
    await commands.saveItem(item, quality);
  },
  saveChat: async (item) => {
    await commands.saveChat(item);
  },
  cancel: async (item) => {
    await commands.cancelSave(item);
  },
  cancelChat: async (item) => {
    await commands.cancelChat(item);
  },
  running: commands.runningSaves,
  subscribe: async (listener) => {
    const channel = new Channel<DownloadEventDto>();
    channel.onmessage = listener;
    await commands.subscribeDownloadEvents(channel);
  },
  promotions: commands.runningPromotions,
  subscribePromotions: async (listener) => {
    const channel = new Channel<PromotionDto>();
    channel.onmessage = listener;
    await commands.subscribePromotionEvents(channel);
  },
};

const translation: TranslationSource = {
  modes: commands.watchModes,
  setCaptionMode: async (mode) => {
    await commands.setCaptionMode(mode);
  },
  setChatMode: async (mode) => {
    await commands.setChatMode(mode);
  },
  subscribe: async (listener) => {
    const channel = new Channel<TranslationEvent>();
    channel.onmessage = listener;
    await commands.subscribeTranslation(channel);
  },
  prepare: commands.prepareTranslation,
  retry: async () => {
    await commands.retryTranslation();
  },
  captions: (item, clock, alone) =>
    commands.translatedCaptions(item, clock.on, lengthOf(clock), alone),
  wantCaptions: async (wanted) => {
    await commands.wantCaptions(wanted);
  },
  chat: (item, index, from, to) =>
    index === null
      ? commands.translatedLiveChat(item, from, to)
      : commands.translatedChat(item, index, from, to),
  wantChat: async (wanted) => {
    await commands.wantChat(wanted);
  },
};

const live: LiveSource = {
  recordings: commands.liveRecordings,
  subscribe: async (listener) => {
    const channel = new Channel<RecordingDto>();
    channel.onmessage = listener;
    await commands.subscribeLiveEvents(channel);
  },
  trash: commands.listTrash,
  deleteMedia: commands.deleteMedia,
  restore: async (item, version) => {
    await commands.restoreVersion(item, version);
  },
  deleteTrash: async (paths) => {
    await commands.deleteTrash(paths);
  },
};

const plans: PlansSource = {
  list: commands.downloadPlans,
  setRules: commands.setRules,
  preview: commands.previewCondition,
  channelName: async (id) => (await commands.findYoutubeChannels(id))[0]?.name,
  channelPlaylists: commands.channelPlaylists,
  startBatches: commands.startBatches,
  stopBatch: commands.stopBatch,
  removeBatch: commands.removeBatch,
};

const ytDlpSource: YtDlpSource = {
  status: commands.ytDlpStatus,
  check: commands.checkYtDlp,
  setChannel: commands.setYtDlpChannel,
  rollBack: commands.rollBackYtDlp,
  openRelease: async () => {
    await commands.openYtDlpRelease();
  },
  subscribe: async (listener) => {
    const channel = new Channel<YtDlpStatus>();
    channel.onmessage = listener;
    await commands.subscribeYtDlpEvents(channel);
  },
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
  signIn: async () => {
    await commands.signIn();
  },
  importFile: commands.importCookieFile,
  signOut: async () => {
    await commands.signOut();
  },
  check: commands.checkAccount,
  channels: commands.listYoutubeChannels,
  choose: async (pageId) => {
    await commands.chooseYoutubeChannel(pageId);
  },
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
        ytDlpSource={ytDlpSource}
        live={live}
        openLogs={async () => {
          await commands.openLogFolder();
        }}
        account={account}
        organize={organize}
        translation={translation}
      />
    </FirstRun>
    <ConfirmDialog />
    <QuitDialog
      subscribe={async (listener) => {
        const channel = new Channel<RunningWorkDto>();
        channel.onmessage = listener;
        await commands.subscribeQuitRequests(channel);
      }}
      quit={async () => {
        await commands.quitApp();
      }}
    />
    <ToastHost />
  </WindowFrame>
));
