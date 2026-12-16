import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import type { YtDlpSource } from "./source";

const nightly = "2026.12.14.235905";

/** Pretends to update the bundled yt-dlp to a nightly, with an earlier one to roll back to. */
export function ytDlpFixture(): YtDlpSource {
  let emit: (status: YtDlpStatus) => void = () => {};
  let status: YtDlpStatus = {
    channel: "nightly",
    current: { version: nightly, downloaded: true },
    previous: "2026.12.12",
    checking: false,
    lastCheck: { at: new Date().toISOString(), outcome: { kind: "upToDate" } },
  };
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
