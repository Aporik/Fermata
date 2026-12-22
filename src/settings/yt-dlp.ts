import { createSignal } from "solid-js";
import type { YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import { createReading } from "../ui/reading";
import type { YtDlpSource } from "./source";

export type YtDlp = ReturnType<typeof createYtDlp>;

type Task = "check" | "setChannel" | "rollBack";

/** Follows the yt-dlp status, including checks that run in the background. */
export function createYtDlp(options: { source: () => YtDlpSource }) {
  const status = createReading<YtDlpStatus>({
    subscribe: (listener) => options.source().subscribe(listener),
    read: () => options.source().status(),
  });
  const [running, setRunning] = createSignal<Task>();
  const [problem, setProblem] = createSignal<string>();
  async function run(name: Task, task: (source: YtDlpSource) => Promise<YtDlpStatus>) {
    if (running()) return;
    setRunning(name);
    setProblem(undefined);
    try {
      status.set(await task(options.source()));
    } catch (error) {
      setProblem(String(error));
    } finally {
      setRunning(undefined);
    }
  }
  return {
    reading: status,
    /** `undefined` until it is read. */
    status: status.value,
    /** A command is running, or a check runs in the background. */
    busy: () => running() !== undefined || (status.value()?.checking ?? false),
    /** The command that is running. */
    running,
    /** Why the last command failed. */
    problem,
    dismiss: () => setProblem(undefined),
    check: () => run("check", (source) => source.check()),
    setChannel: (channel: YtDlpChannel) =>
      run("setChannel", (source) => source.setChannel(channel)),
    rollBack: () => run("rollBack", (source) => source.rollBack()),
    openRelease: () => {
      options
        .source()
        .openRelease()
        .catch((error: unknown) => setProblem(String(error)));
    },
  };
}
