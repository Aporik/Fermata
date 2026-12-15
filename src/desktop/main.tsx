import { Channel } from "@tauri-apps/api/core";
import { ImportScreen } from "../import/import-screen";
import type { ImportSource } from "../import/import-source";
import { mount } from "../ui/mount";
import { commands, type EntryStatus, type Found } from "./bindings";

const source: ImportSource = {
  library: commands.importLibrary,
  pick: commands.pickImportSources,
  plan: (paths, onFound) => {
    const channel = new Channel<Found>();
    channel.onmessage = onFound;
    return commands.planImport(paths, channel);
  },
  setExcluded: commands.setImportExcluded,
  move: commands.moveImportEntries,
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

mount(() => <ImportScreen source={source} />);
