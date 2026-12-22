import { createSignal } from "solid-js";
import type { AccountDto } from "../desktop/bindings";
import { confirm } from "../ui/components/dialog";
import { createReading } from "../ui/reading";
import type { AccountSource } from "./source";

export type Account = ReturnType<typeof createAccount>;

export type AccountTask = "signIn" | "importFile" | "check" | "choose" | "signOut";

/** The YouTube account of this install, kept up to date, and what can be done with it. */
export function createAccount(source: () => AccountSource) {
  const account = createReading<AccountDto>({
    subscribe: (listener) => source().subscribe(listener),
    read: () => source().status(),
  });
  const [running, setRunning] = createSignal<AccountTask>();
  const [failure, setFailure] = createSignal<string>();
  async function run(name: AccountTask, task: (source: AccountSource) => Promise<unknown>) {
    if (running()) return;
    setRunning(name);
    setFailure(undefined);
    try {
      await task(source());
    } catch (error) {
      setFailure(String(error));
    } finally {
      setRunning(undefined);
    }
  }
  return {
    reading: account,
    /** `undefined` until it is read. */
    status: () => account.value()?.status,
    signedIn: () => account.value()?.status === "signedIn",
    running,
    failure,
    dismiss: () => setFailure(undefined),
    /** Resolves when the sign-in window closes, signed in or not. */
    signIn: () => run("signIn", (source) => source.signIn()),
    importFile: () => run("importFile", (source) => source.importFile()),
    check: () => run("check", async (source) => account.set(await source.check())),
    channels: () => source().channels(),
    choose: (pageId: string | null) => run("choose", (source) => source.choose(pageId)),
    async signOut() {
      const agreed = await confirm({
        title: "로그아웃할까요?",
        description:
          "앱에 남은 YouTube 로그인을 지워요. 멤버십 영상을 다시 저장하려면 다시 로그인해야 해요.",
        confirmLabel: "로그아웃",
        danger: true,
      });
      if (agreed) await run("signOut", (source) => source.signOut());
    },
  };
}
