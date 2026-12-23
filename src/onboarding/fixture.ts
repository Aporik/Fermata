import type { ArchiveStatus } from "../desktop/bindings";
import type { ArchiveSource } from "./source";

const picked = "D:\\Fermata Archive";

const opened: ArchiveStatus = {
  kind: "open",
  root: picked,
  connected: true,
  away: null,
  conflicts: [],
};

const conflicted: ArchiveStatus = {
  ...opened,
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

const delay = <T>(value: T) => new Promise<T>((done) => setTimeout(() => done(value), 400));

/**
 * Creating succeeds. Opening refuses the picked folder, which is not an Archive, and the chosen
 * one stays as it was.
 */
function fixture(initial: ArchiveStatus): ArchiveSource {
  let current = initial;
  return {
    status: async () => current,
    connection: async () => (current.kind === "open" ? current : { connected: true, away: null }),
    relocate: (folder) => Promise.reject(new Error(`${folder} is not a Fermata Archive`)),
    pick: async () => picked,
    choose: (folder, intent) =>
      delay<ArchiveStatus>(
        intent === "create"
          ? opened
          : {
              kind: "closed",
              chosen: initial.kind === "closed" ? initial.chosen : null,
              problem: initial.kind === "closed" ? initial.problem : null,
              refused: {
                folder,
                cause: "notAnArchive",
                detail: `${folder} is not a Fermata Archive`,
              },
            },
      ),
    reopen: () => delay(initial),
  };
}

export const onboardingFixtures: Record<string, () => ArchiveSource> = {
  "first-run": () => fixture({ kind: "closed", chosen: null, problem: null, refused: null }),
  "first-run-missing": () =>
    fixture({
      kind: "closed",
      chosen: "E:\\Fermata Archive",
      refused: null,
      problem: {
        folder: "E:\\Fermata Archive",
        cause: "noDrive",
        detail: "E:\\Fermata Archive is disconnected",
      },
    }),
  "first-run-damaged": () =>
    fixture({
      kind: "closed",
      chosen: "E:\\Fermata Archive",
      refused: null,
      problem: {
        folder: "E:\\Fermata Archive",
        cause: "damaged",
        detail:
          "E:\\Fermata Archive\\archive.json cannot be read: EOF while parsing an object at line 1 column 1",
      },
    }),
  "first-run-conflicts": () => fixture(conflicted),
  "archive-disconnected": () => fixture({ ...opened, connected: false, away: "noDrive" }),
};
