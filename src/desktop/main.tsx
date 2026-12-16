import { Channel, convertFileSrc } from "@tauri-apps/api/core";
import { ChannelsApp } from "../channels/channels-app";
import type { ChannelsSource } from "../channels/source";
import type { ImportSource } from "../import/import-source";
import type { LibrarySource } from "../library/source";
import { FirstRun } from "../onboarding/first-run";
import type { ArchiveSource } from "../onboarding/source";
import { mount } from "../ui/mount";
import { commands, type EntryStatus, type Found, type ScanEventDto } from "./bindings";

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

const channels: ChannelsSource = {
  list: commands.listChannels,
  get: commands.getChannel,
  lookup: commands.lookupYoutubeChannel,
  register: commands.registerChannel,
  rename: commands.renameChannel,
  linkSource: commands.linkChannelSource,
  refresh: async (id, full) => {
    await commands.refreshChannel(id, full);
  },
  refreshSubscribed: commands.refreshSubscribed,
  setRefreshPaused: commands.setRefreshPaused,
  refreshStatus: commands.refreshStatus,
  subscribeEvents: async (listener) => {
    const channel = new Channel<ScanEventDto>();
    channel.onmessage = listener;
    await commands.subscribeChannelEvents(channel);
  },
  thumbnailUrl: (item) => (item.hasThumbnail ? convertFileSrc(item.id, "thumb") : undefined),
  openItem: (item) => source.open(item),
};

const library: LibrarySource = {
  search: commands.searchLibrary,
  open: (item) => source.open(item),
  reveal: async (item) => {
    await commands.revealItem(item);
  },
  thumbnailUrl: (item) => (item.hasThumbnail ? convertFileSrc(item.id, "thumb") : undefined),
};

const archive: ArchiveSource = {
  status: commands.archiveStatus,
  pick: commands.pickArchiveFolder,
  choose: commands.chooseArchive,
};

mount(() => (
  <FirstRun source={archive}>
    <ChannelsApp channels={channels} imports={source} library={library} />
  </FirstRun>
));
