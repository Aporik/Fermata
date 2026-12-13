import { Channel } from "@tauri-apps/api/core";
import { ImportScreen } from "../import/import-screen";
import type { ImportSource } from "../import/import-source";
import { mount } from "../ui/mount";
import { commands, type ImportStatus } from "./bindings";

const source: ImportSource = {
  library: commands.importLibrary,
  createChannel: commands.createLocalChannel,
  pickFile: commands.pickImportSource,
  start: (request, onStatus) => {
    const channel = new Channel<ImportStatus>();
    channel.onmessage = onStatus;
    return commands.startImport(request, channel);
  },
  cancel: async (job) => {
    await commands.cancelImport(job);
  },
  open: async (item) => {
    await commands.openItem(item);
  },
};

mount(() => <ImportScreen source={source} />);
