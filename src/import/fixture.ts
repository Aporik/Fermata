import type { ImportLibrary, ImportStatus } from "../desktop/bindings";
import type { ImportSource } from "./import-source";

/** How the fixture's imports end. `stalls` waits at 40% until it is cancelled. */
type Ending = "done" | "stalls" | "fails";

const sample = (): ImportLibrary => ({
  archive: "D:\\Fermata Archive",
  channels: [
    {
      id: "channel-1",
      name: "느린오후 녹음실",
      items: [
        { id: "item-1", title: "2019 봄 공연 실황", media: "video", missing: false },
        { id: "item-2", title: "새벽 라디오 12회", media: "audio", missing: false },
      ],
    },
  ],
  missingTool: null,
});

export const importFixtures: Record<string, () => ImportSource> = {
  import: () => fixture(sample(), "done"),
  "import-empty": () => fixture({ ...sample(), channels: [] }, "done"),
  "import-missing-tool": () =>
    fixture({ ...sample(), missingTool: "ffmpeg was not found in PATH" }, "done"),
  "import-stalls": () => fixture(sample(), "stalls"),
  "import-fails": () => fixture(sample(), "fails"),
};

function fixture(library: ImportLibrary, ending: Ending): ImportSource {
  let jobs = 0;
  const cancels = new Map<number, () => void>();
  return {
    library: async () => structuredClone(library),
    createChannel: async (name) => {
      const channel = { id: `channel-${library.channels.length + 1}`, name, items: [] };
      library.channels.push(channel);
      return channel;
    },
    pickFile: async () => "C:\\Users\\Creator\\Videos\\2020 여름 공연.mp4",
    open: async () => {},
    cancel: async (job) => cancels.get(job)?.(),
    start: async (request, onStatus) => {
      const job = ++jobs;
      const steps: ImportStatus[] = [{ state: "probing" }];
      if (ending === "fails") {
        steps.push({
          state: "failed",
          reason: "unsupported",
          detail: `${request.source} has no audio or video that Fermata can import`,
        });
      } else {
        for (const percent of [0, 20, 40, 60, 80, 100]) {
          steps.push({ state: "copying", positionMs: percent * 600, durationMs: 60_000 });
          if (ending === "stalls" && percent === 40) break;
        }
        if (ending === "done") steps.push({ state: "publishing" });
      }
      const timer = setInterval(() => {
        const next = steps.shift();
        if (next) onStatus(next);
        if (steps.length > 0 || ending === "stalls") return;
        clearInterval(timer);
        if (ending === "done") {
          const item = `item-${Date.now()}`;
          const title = request.source
            .split("\\")
            .pop()!
            .replace(/\.[^.]+$/, "");
          const channel = library.channels.find((channel) => channel.id === request.channel);
          channel?.items.push({ id: item, title, media: "video", missing: false });
          onStatus({ state: "done", item });
        }
      }, 400);
      cancels.set(job, () => {
        clearInterval(timer);
        onStatus({ state: "cancelled" });
      });
      return job;
    },
  };
}
