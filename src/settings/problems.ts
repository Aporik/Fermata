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
  /** Beside the entry to Settings and in its list. */
  badge: string;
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
    badge: "로그인 만료",
    title: "로그인이 만료됐어요",
    icon: "key",
    fix: "다시 로그인",
    target: toControl("setting-sign-in"),
  },
  signInNeeded: {
    badge: "로그인 필요",
    title: "로그인이 필요해요",
    icon: "key",
    fix: "로그인",
    target: toControl("setting-sign-in"),
  },
  toolMissing: {
    badge: "다운로드 도구 없음",
    title: "다운로드 도구가 없어요",
    note: "yt-dlp 파일이 없어 영상을 받지 못해요.",
    icon: "warning",
    fix: "도구 받기",
    target: toControl("setting-tool"),
  },
};

/** The one list of problems that Home's notices and the entry to Settings both show. */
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

/** What the entry to Settings says of all of them. */
export function problemBadge(problems: Problem[]): string | undefined {
  const [first, ...others] = problems;
  if (!first) return undefined;
  return others.length ? `문제 ${problems.length}개` : problemWords[first.kind].badge;
}
