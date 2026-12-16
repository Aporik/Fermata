import type { ArchiveStatus } from "../desktop/bindings";
import type { ArchiveSource } from "./source";

const picked = "D:\\Fermata Archive";

const opened: ArchiveStatus = { kind: "open", root: picked, conflicts: [] };

const conflicted: ArchiveStatus = {
  kind: "open",
  root: picked,
  conflicts: [
    {
      kind: "channel",
      id: "0b9f6c1e-3f0c-4f43-9a51-6a2f0d3c8e11",
      folders: ["channels/느린오후 녹음실", "channels/느린오후 녹음실 (2)"],
    },
    {
      kind: "itemSource",
      id: "dQw4w9WgXcQ",
      folders: [
        "channels/느린오후 녹음실/items/2019 봄 공연 실황",
        "channels/새벽 라디오/items/2019 봄 공연",
      ],
    },
  ],
};

/** Creating succeeds. Opening refuses the picked folder, which is not an Archive. */
function fixture(initial: ArchiveStatus): ArchiveSource {
  const delay = <T>(value: T) => new Promise<T>((done) => setTimeout(() => done(value), 400));
  return {
    status: async () => initial,
    pick: async () => picked,
    choose: (folder, intent) =>
      delay<ArchiveStatus>(
        intent === "create"
          ? opened
          : {
              kind: "closed",
              chosen: initial.kind === "closed" ? initial.chosen : null,
              disconnected: initial.kind === "closed" && initial.disconnected,
              problem: { folder, detail: `${folder} is not a Fermata Archive` },
            },
      ),
  };
}

export const onboardingFixtures: Record<string, () => ArchiveSource> = {
  "first-run": () => fixture({ kind: "closed", chosen: null, disconnected: false, problem: null }),
  "first-run-missing": () =>
    fixture({
      kind: "closed",
      chosen: "E:\\Fermata Archive",
      disconnected: true,
      problem: {
        folder: "E:\\Fermata Archive",
        detail: "E:\\Fermata Archive: 지정된 경로를 찾을 수 없습니다. (os error 3)",
      },
    }),
  "first-run-conflicts": () => fixture(conflicted),
};
