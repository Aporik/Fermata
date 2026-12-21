import { createMemo, createStore } from "solid-js";
import type { ChannelId, ScanEventDto } from "../desktop/bindings";
import type { Scan } from "./source";

function started(full = true): Scan {
  return { active: true, full, pages: 0, observed: 0, created: 0, feedError: null, error: null };
}

type ChannelScans = { continuing: boolean; sources: Record<string, Scan> };

function aggregate(channel: ChannelScans): Scan {
  const sources = Object.values(channel.sources);
  return {
    active: channel.continuing || sources.some((scan) => scan.active),
    full: sources.some((scan) => scan.full),
    pages: sources.reduce((sum, scan) => sum + scan.pages, 0),
    observed: sources.reduce((sum, scan) => sum + scan.observed, 0),
    created: sources.reduce((sum, scan) => sum + scan.created, 0),
    feedError:
      sources
        .map((scan) => scan.feedError)
        .filter(Boolean)
        .join(" · ") || null,
    error:
      sources
        .map((scan) => scan.error)
        .filter(Boolean)
        .join(" · ") || null,
  };
}

/** Follows the scans of every channel from their events. */
export function createScans() {
  const [byChannel, setScans] = createStore<Record<string, ChannelScans>>({});
  const scans = createMemo(() =>
    Object.fromEntries(Object.entries(byChannel).map(([id, channel]) => [id, aggregate(channel)])),
  );
  return {
    scans,
    /** Channels that were being scanned before anything listened. */
    resume: (active: ChannelId[]) => {
      setScans((draft) => {
        for (const id of active) draft[id] ??= { continuing: true, sources: {} };
      });
    },
    receive: (event: ScanEventDto) => {
      // A background poll found items. No scan runs.
      if (event.state === "discovered") return;
      const id = event.channelId;
      setScans((draft) => {
        const key = `${event.source.provider}:${event.source.id}`;
        const channel = (draft[id] ??= { continuing: false, sources: {} });
        if (event.state === "started") {
          if (!channel.continuing && !Object.values(channel.sources).some((scan) => scan.active))
            channel.sources = {};
          channel.sources[key] = started(event.full);
          channel.continuing = false;
          return;
        }
        const scan = (channel.sources[key] ??= started());
        if (event.state === "progress") {
          channel.continuing = false;
          scan.active = true;
          scan.pages = event.pages;
          scan.observed += event.observed;
          scan.created += event.created;
          scan.feedError = event.feedError ?? scan.feedError;
        } else {
          channel.continuing = event.continuing;
          scan.active = false;
          if (event.state === "failed") scan.error = event.error;
        }
      });
    },
  };
}
