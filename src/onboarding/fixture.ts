import type { ArchiveStatus, Leftover } from "../desktop/bindings";
import type { ArchiveSource } from "./source";

const picked = "D:\\Fermata Archive";

const opened: ArchiveStatus = {
  kind: "open",
  root: picked,
  connected: true,
  conflicts: [],
  staging: { kind: "read", leftovers: [] },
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

const leftovers: Leftover[] = [
  { name: "2f6c1d0e-7a4b-4c8e-9f21-5b3a6d7e8f90.mkv", kind: "media", size: 1_843_200_000 },
  { name: "8e1a4c2b-3d5f-4a6b-8c7d-9e0f1a2b3c4d", kind: "folder", size: 412_000_000 },
  { name: "c3d4e5f6-a7b8-4c9d-8e0f-1a2b3c4d5e6f-thumbnail.webp", kind: "file", size: 84_000 },
];

const delay = <T>(value: T) => new Promise<T>((done) => setTimeout(() => done(value), 400));

/** Creating succeeds. Opening refuses the picked folder, which is not an Archive. */
function fixture(initial: ArchiveStatus): ArchiveSource {
  let current = initial;
  return {
    status: async () => current,
    connected: async () => current.kind !== "open" || current.connected,
    relocate: (folder) => Promise.reject(new Error(`${folder} is not a Fermata Archive`)),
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
    clear: (names) => {
      if (current.kind === "open" && current.staging.kind === "read") {
        const left = current.staging.leftovers.filter((leftover) => !names.includes(leftover.name));
        current = { ...current, staging: { kind: "read", leftovers: left } };
      }
      return delay(current);
    },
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
  "first-run-leftovers": () => fixture({ ...opened, staging: { kind: "read", leftovers } }),
  "archive-disconnected": () => fixture({ ...opened, connected: false }),
};
