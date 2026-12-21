import { createContext } from "solid-js";

export interface ArchiveConnection {
  /** Whether the open Archive's folder is reachable. While it is not, only browsing works. */
  connected(): boolean;
  /** Why it is not, in a sentence, where Fermata can tell. */
  away(): string | undefined;
  /** Asks for the folder that the Archive moved to, and restarts to open it there. */
  relocate(): Promise<void>;
}

export const ArchiveConnected = createContext<ArchiveConnection>({
  connected: () => true,
  away: () => undefined,
  relocate: async () => {},
});
