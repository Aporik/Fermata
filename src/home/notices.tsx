import { createMemo, createSignal, onSettled, Show } from "solid-js";
import type { AccountSource } from "../account/source";
import type { AccountStatusDto } from "../desktop/bindings";
import type { Downloads } from "../downloads/downloads";
import type { YtDlp } from "../settings/yt-dlp";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import styles from "./home-screen.module.css";

const openSettings = () => {
  location.hash = "settings";
};

const time = new Intl.DateTimeFormat("ko-KR", { timeStyle: "short" });

/** What keeps Fermata from collecting, with where to fix it. */
export function Notices(props: { account: AccountSource; downloads: Downloads; ytDlp: YtDlp }) {
  const [account, setAccount] = createSignal<AccountStatusDto>();
  onSettled(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    // A change that arrives before the first answer is newer than it.
    let heard = false;
    async function follow() {
      const unsubscribe = await props.account.subscribe((next) => {
        heard = true;
        if (!disposed) setAccount(next.status);
      });
      if (disposed) return unsubscribe();
      stop = unsubscribe;
      const first = await props.account.status();
      if (!disposed && !heard) setAccount(first.status);
    }
    // Settings shows why the account cannot be read.
    void follow().catch(() => undefined);
    return () => {
      disposed = true;
      stop?.();
    };
  });

  const saves = createMemo(() =>
    props.downloads.items().flatMap((item) => props.downloads.status(item) ?? []),
  );
  const blocked = createMemo(() => saves().filter((save) => save.state === "blocked").length);
  /** When the last save that YouTube turned away for its rate tries again. */
  const limited = createMemo(() =>
    saves()
      .flatMap((save) =>
        save.state === "retrying" &&
        save.at &&
        (save.reason === "limited" || save.reason === "botCheck")
          ? [save.at]
          : [],
      )
      .sort((a, b) => Date.parse(a) - Date.parse(b))
      .at(-1),
  );
  return (
    <div class={styles.notices}>
      <Show when={account() === "expired" || (account() === "signedOut" && blocked() > 0)}>
        <Alert
          tone="warning"
          icon="key"
          title={account() === "expired" ? "로그인이 만료됐어요" : "로그인이 필요해요"}
          action={
            <Button variant="outline" onClick={openSettings}>
              {account() === "expired" ? "다시 로그인" : "로그인"}
            </Button>
          }
        >
          <Show when={blocked()}>영상 {blocked()}개를 받지 못하고 있어요.</Show>
        </Alert>
      </Show>
      <Show when={props.ytDlp.status()?.current === null && !props.ytDlp.status()?.checking}>
        <Alert
          tone="warning"
          title="다운로드 도구가 없어요"
          action={
            <Button variant="outline" onClick={openSettings}>
              설정
            </Button>
          }
        />
      </Show>
      <Show when={limited()}>
        {(at) => (
          <Alert tone="warning" title="YouTube가 요청을 제한하고 있어요">
            {time.format(new Date(at()))} 이후 다시 받아요.
          </Alert>
        )}
      </Show>
    </div>
  );
}
