import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import type { YtDlpSource } from "./source";

const nightly = "2026.12.14.235905";

const failed: YtDlpStatus["lastCheck"] = {
  at: new Date().toISOString(),
  outcome: { kind: "failed", failure: "network", detail: "dns error" },
};

/** How the preview's yt-dlp starts. */
const starts = {
  updated: {
    channel: "nightly",
    current: { version: nightly, downloaded: true },
    previous: "2026.12.12",
    checking: false,
    lastCheck: { at: new Date().toISOString(), outcome: { kind: "upToDate" } },
  },
  failed: {
    channel: "nightly",
    current: { version: nightly, downloaded: true },
    previous: null,
    checking: false,
    lastCheck: failed,
  },
  missing: {
    channel: "nightly",
    current: null,
    previous: null,
    checking: false,
    lastCheck: failed,
  },
  bundled: {
    channel: "bundled",
    current: { version: "2026.10.22", downloaded: false },
    previous: null,
    checking: false,
    lastCheck: null,
  },
} satisfies Record<string, YtDlpStatus>;

/** Pretends to update the bundled yt-dlp to a nightly, with an earlier one to roll back to. */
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
      update({ channel, checking: channel !== "bundled" });
      if (channel !== "bundled") await wait();
      return update({
        checking: false,
        current:
          channel === "bundled"
            ? { version: "2026.12.12", downloaded: false }
            : { version: channel === "nightly" ? nightly : "2026.12.12", downloaded: true },
      });
    },
    rollBack: async () => {
      const current = status.current?.version ?? null;
      return update({
        current: { version: status.previous, downloaded: true },
        previous: current,
      });
    },
    openRelease: async () => {},
    subscribe: async (listener) => {
      emit = listener;
    },
  };
}
