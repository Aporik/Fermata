import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import type { SystemSource, YtDlpSource } from "./source";

const nightly = "2026.12.14.235905";

const failed: YtDlpStatus["lastCheck"] = {
  at: new Date().toISOString(),
  outcome: { kind: "failed", failure: "network", detail: "dns error" },
};

/** The preview has no log folder. */
export function systemFixture(): SystemSource {
  let autostart = true;
  return {
    autostart: async () => autostart,
    setAutostart: async (on) => {
      autostart = on;
    },
    openLogs: async () => {},
  };
}

/** How the preview's yt-dlp starts. */
const starts = {
  updated: {
    channel: "nightly",
    current: { version: nightly, downloaded: true },
    checking: false,
    lastCheck: { at: new Date().toISOString(), outcome: { kind: "upToDate" } },
  },
  failed: {
    channel: "nightly",
    current: { version: nightly, downloaded: true },
    checking: false,
    lastCheck: failed,
  },
  missing: {
    channel: "nightly",
    current: null,
    checking: false,
    lastCheck: failed,
  },
} satisfies Record<string, YtDlpStatus>;

/** Pretends to switch the channel, and to be limited by GitHub on a check. */
export function ytDlpFixture(start: keyof typeof starts = "updated"): YtDlpSource {
  let emit: (status: YtDlpStatus) => void = () => {};
  let status: YtDlpStatus = starts[start];
  const update = (next: Partial<YtDlpStatus>) => {
    status = { ...status, ...next };
    emit(status);
    return status;
  };
  const wait = () => new Promise((resolve) => window.setTimeout(resolve, 800));
  return {
    status: async () => status,
    check: async () => {
      update({ checking: true });
      await wait();
      if (!status.current)
        return update({
          checking: false,
          current: { version: nightly, downloaded: true },
          lastCheck: {
            at: new Date().toISOString(),
            outcome: { kind: "updated", tag: nightly },
          },
        });
      return update({
        checking: false,
        lastCheck: {
          at: new Date().toISOString(),
          outcome: {
            kind: "failed",
            failure: "limited",
            detail: "http status: 429",
          },
        },
      });
    },
    setChannel: async (channel: YtDlpChannel) => {
      update({ channel, checking: true });
      await wait();
      const tag = channel === "nightly" ? nightly : "2026.12.12";
      return update({
        checking: false,
        current: { version: tag, downloaded: true },
        lastCheck: { at: new Date().toISOString(), outcome: { kind: "updated", tag } },
      });
    },
    openRelease: async () => {},
    subscribe: async (listener) => {
      emit = listener;
    },
  };
}
