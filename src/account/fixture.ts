import type { AccountDto, YoutubeChannelDto } from "../desktop/bindings";
import { artwork } from "../preview/artwork";
import type { AccountSource } from "./source";

/** Signs in after a moment, with two channels to act as. Never reaches YouTube. */
export function accountFixture(
  initial: AccountDto = { status: "signedOut", source: null },
  /** The first read fails. */
  fails = false,
) {
  let account = initial;
  let reads = 0;
  let emit: (account: AccountDto) => void = () => {};
  let chosen: string | null = null;
  const set = (next: AccountDto) => {
    account = next;
    emit(next);
  };
  const channels = (): YoutubeChannelDto[] => [
    {
      name: "미리보기 계정",
      handle: "@preview",
      photo: artwork(4, { width: 108, height: 108 }),
      pageId: null,
      selected: chosen === null,
    },
    {
      name: "미리보기 브랜드 채널",
      handle: "@preview-brand",
      photo: artwork(9, { width: 108, height: 108 }),
      pageId: "brand",
      selected: chosen === "brand",
    },
  ];
  return {
    status: async () => {
      if (fails && reads++ === 0) throw new Error("Fixture failure");
      return account;
    },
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
    check: async () => {
      await new Promise((resolve) => window.setTimeout(resolve, 800));
      return account;
    },
    channels: async () => channels(),
    choose: async (pageId) => {
      chosen = pageId;
    },
  } satisfies AccountSource;
}
