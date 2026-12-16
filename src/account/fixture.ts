import type { AccountDto, YoutubeChannelDto } from "../desktop/bindings";
import type { AccountSource } from "./source";

/** Signs in after a moment, with two channels to act as. Never reaches YouTube. */
export function accountFixture(initial: AccountDto = { status: "signedOut", source: null }) {
  let account = initial;
  let emit: (account: AccountDto) => void = () => {};
  let chosen: string | null = null;
  const set = (next: AccountDto) => {
    account = next;
    emit(next);
  };
  const channels = (): YoutubeChannelDto[] => [
    { name: "미리보기 계정", pageId: null, selected: chosen === null },
    { name: "미리보기 브랜드 채널", pageId: "brand", selected: chosen === "brand" },
  ];
  return {
    status: async () => account,
    subscribe: async (listener) => {
      emit = listener;
      return () => {
        emit = () => {};
      };
    },
    signIn: () =>
      new Promise<void>((resolve) => {
        window.setTimeout(() => {
          set({ status: "signedIn", source: "profile" });
          resolve();
        }, 800);
      }),
    importFile: async () => {
      set({ status: "signedIn", source: "file" });
      return true;
    },
    signOut: async () => {
      chosen = null;
      set({ status: "signedOut", source: null });
    },
    check: async () => account,
    channels: async () => channels(),
    choose: async (pageId) => {
      chosen = pageId;
    },
  } satisfies AccountSource;
}
