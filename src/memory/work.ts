import type { MemoryFetchProgress, MemoryIndexProgress } from "../desktop/bindings";
import { formatWhole } from "../ui/format";

/** What the bar of a run says, and how far it is. `null` while that is unknown. */
export function indexingBar({ stage, total, done }: MemoryIndexProgress): {
  label: string;
  value: number | null;
} {
  switch (stage) {
    case "embedding":
      if (total > 0) return { label: `${done} / ${total}`, value: (done / total) * 100 };
      return { label: "정리 중", value: null };
    case "syncing":
      return { label: "정리 중", value: null };
    case "song_talk":
      return { label: "노래 곁의 말 찾는 중", value: null };
    default: {
      const _exhaustive: never = stage;
      return _exhaustive;
    }
  }
}

/** What to do about the broadcasts that an ended fetch could not read without access. */
export function signInNotice({ running, skippedSignIn }: MemoryFetchProgress): string | undefined {
  if (running || skippedSignIn === 0) return undefined;
  // A signed-in account that is no member is refused too.
  return `볼 수 있는 계정으로 로그인하면 회원 전용 방송 ${formatWhole(skippedSignIn)}개도 읽을 수 있어요.`;
}
