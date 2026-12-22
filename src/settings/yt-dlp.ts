import { createSignal, onSettled } from "solid-js";
import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import type { YtDlpSource } from "./source";

export type YtDlp = ReturnType<typeof createYtDlp>;

/** Follows the yt-dlp status, including checks that run in the background. */
export function createYtDlp(options: { source: () => YtDlpSource }) {
  const [status, setStatus] = createSignal<YtDlpStatus>();
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [unread, setUnread] = createSignal(false);
  onSettled(() => {
    let disposed = false;
    // An event that arrives before the first answer is newer than it.
    let heard = false;
    async function follow() {
      const source = options.source();
      await source.subscribe((next) => {
        heard = true;
        if (!disposed) setStatus(next);
      });
      const first = await source.status();
      if (!disposed && !heard) setStatus(first);
    }
    void follow().catch((error: unknown) => {
      setUnread(true);
      setProblem(String(error));
    });
    return () => {
      disposed = true;
    };
  });
  function run(task: (source: YtDlpSource) => Promise<YtDlpStatus>) {
    if (busy()) return;
    setBusy(true);
    setProblem(undefined);
    task(options.source())
      .then(setStatus, (error: unknown) => setProblem(String(error)))
      .finally(() => setBusy(false));
  }
  return {
    status,
    /** The first answer is still on its way. */
    loading: () => !status() && !unread(),
    /** A command is running, or a check runs in the background. */
    busy: () => busy() || (status()?.checking ?? false),
    problem,
    dismiss: () => setProblem(undefined),
    check: () => run((source) => source.check()),
    setChannel: (channel: YtDlpChannel) => run((source) => source.setChannel(channel)),
    rollBack: () => run((source) => source.rollBack()),
    openRelease: () => {
      options
        .source()
        .openRelease()
        .catch((error: unknown) => setProblem(String(error)));
    },
  };
}
