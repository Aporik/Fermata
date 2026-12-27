import { createMemo } from "solid-js";
import type { Account } from "../account/account";
import type { Downloads } from "../downloads/downloads";
import type { IconName } from "../ui/components/icon";
import { toControl, type SettingsTarget } from "./target";
import type { YtDlp } from "./yt-dlp";

/** Something that keeps Fermata from collecting until the person acts. */
export type Problem =
  | { kind: "signInExpired" | "signInNeeded"; /** Saves that wait for a sign-in. */ saves: number }
  | { kind: "toolMissing" };

interface Words {
  title: string;
  /** What it stops, where no number of saves tells it. */
  note?: string;
  icon: IconName;
  /** What the button that leads to `target` says. */
  fix: string;
  target: SettingsTarget;
}

export const problemWords: Record<Problem["kind"], Words> = {
  signInExpired: {
    title: "로그인이 만료됐어요",
    icon: "key",
    fix: "다시 로그인",
    target: toControl("setting-sign-in"),
  },
  signInNeeded: {
    title: "로그인이 필요해요",
    icon: "key",
    fix: "로그인",
    target: toControl("setting-sign-in"),
  },
  toolMissing: {
    title: "다운로드 도구가 없어요",
    note: "영상을 다운로드하지 못하고 있어요.",
    icon: "warning",
    fix: "도구 다운로드",
    target: toControl("setting-tool"),
  },
};

/** The one list of problems that Home shows. The entry to Settings opens on the first. */
export function createProblems(options: { account: Account; downloads: Downloads; ytDlp: YtDlp }) {
  return createMemo(() => {
    const found: Problem[] = [];
    const { account, downloads, ytDlp } = options;
    const saves = downloads
      .items()
      .filter((item) => downloads.status(item)?.state === "blocked").length;
    const signIn = account.status();
    if (signIn === "expired") found.push({ kind: "signInExpired", saves });
    else if (signIn === "signedOut" && saves) found.push({ kind: "signInNeeded", saves });
    const tool = ytDlp.status();
    if (tool && !tool.current && !tool.checking) found.push({ kind: "toolMissing" });
    return found;
  });
}
