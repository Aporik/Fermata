import {
  createMemo,
  createSignal,
  Errored,
  Loading,
  Match,
  onSettled,
  refresh,
  Show,
  Switch,
} from "solid-js";
import type { AccountDto, AccountSourceDto, AccountStatusDto } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Select } from "../ui/components/select";
import { type Status, StatusChip } from "../ui/components/status";
import { Page, Panel } from "../ui/layout/panel";
import type { AccountSource } from "./source";
import styles from "./account-screen.module.css";

const chips: Record<AccountStatusDto, Status> = {
  signedOut: "signInNeeded",
  signedIn: "signedIn",
  expired: "signInExpired",
  unknown: "unchecked",
};

const sources: Record<AccountSourceDto, string> = {
  profile: "앱에서 로그인했어요",
  file: "쿠키 파일을 가져왔어요",
};

/** Stands for the Google account's own channel, which has no page ID. Brand page IDs are digits. */
const OWN = "own";

/** Signs in to YouTube, shows whether the session still works, and picks the channel to act as. */
export function AccountScreen(props: { source: AccountSource }) {
  const [account, setAccount] = createSignal(() => props.source.status());
  const [busy, setBusy] = createSignal(false);
  const [signingIn, setSigningIn] = createSignal(false);
  const [failure, setFailure] = createSignal<string>();
  const signedIn = createMemo(() => account().status === "signedIn");
  const channels = createMemo(() => (signedIn() ? props.source.channels() : []));
  const options = createMemo(() =>
    channels().map((channel) => ({ value: channel.pageId ?? OWN, label: channel.name })),
  );
  const chosen = createMemo(() => channels().find((channel) => channel.selected)?.pageId ?? OWN);
  function receive(next: AccountDto) {
    setAccount(next);
  }
  async function run(task: () => Promise<unknown>) {
    if (busy()) return;
    setBusy(true);
    setFailure(undefined);
    try {
      await task();
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(false);
    }
  }
  const signIn = () =>
    run(async () => {
      setSigningIn(true);
      try {
        // Resolves when the sign-in window closes, signed in or not.
        await props.source.signIn();
      } finally {
        setSigningIn(false);
      }
    });
  const importFile = () => run(() => props.source.importFile());
  const check = () => run(async () => receive(await props.source.check()));
  const choose = (value: string) =>
    run(async () => {
      await props.source.choose(value === OWN ? null : value);
      void refresh(channels);
    });
  async function signOut() {
    const agreed = await confirm({
      title: "로그아웃할까요?",
      description:
        "앱에 남은 YouTube 로그인을 지워요. 멤버십 영상을 다시 저장하려면 다시 로그인해야 해요.",
      confirmLabel: "로그아웃",
      danger: true,
    });
    if (agreed) await run(() => props.source.signOut());
  }
  onSettled(() => {
    let disposed = false;
    let heard = false;
    let stop: (() => void) | undefined;
    // Reads the status again once subscribed, so a change between the first read and the
    // subscription is not lost.
    void props.source
      .subscribe((next) => {
        if (disposed) return;
        heard = true;
        receive(next);
      })
      .then(async (unsubscribe) => {
        if (disposed) return unsubscribe();
        stop = unsubscribe;
        const current = await props.source.status();
        if (!disposed && !heard) receive(current);
      })
      .catch((error: unknown) => setFailure(String(error)));
    return () => {
      disposed = true;
      stop?.();
    };
  });
  const SignInButtons = () => (
    <div class={styles.actions}>
      <Button variant="primary" icon="key" disabled={busy()} onClick={() => void signIn()}>
        앱에서 로그인
      </Button>
      <Button icon="fileText" disabled={busy()} onClick={() => void importFile()}>
        쿠키 파일 가져오기
      </Button>
    </div>
  );
  return (
    <Panel>
      <Page>
        <PageTitle>YouTube 계정</PageTitle>
        <Show when={failure()}>
          {(message) => (
            <div class={styles.notice}>
              <Alert
                tone="danger"
                title="요청을 처리하지 못했어요"
                action={<Button onClick={() => setFailure(undefined)}>닫기</Button>}
              >
                {message()}
              </Alert>
            </div>
          )}
        </Show>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="계정 상태를 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              {String(error())}
            </Alert>
          )}
        >
          <Loading fallback={null}>
            <Show when={signingIn() && !signedIn()}>
              <div class={styles.notice}>
                <Alert tone="info" title="열린 창에서 로그인하세요">
                  YouTube가 로그인을 받으면 창이 저절로 닫혀요.
                </Alert>
              </div>
            </Show>
            <Switch>
              <Match when={account().status === "signedOut"}>
                <p class={styles.lead}>
                  멤버십 영상과 연령 제한 영상을 저장할 때만 로그인 정보를 써요.
                </p>
                <SignInButtons />
              </Match>
              <Match when={account().status !== "signedOut" && account()}>
                {(current) => (
                  <>
                    <div class={styles.summary}>
                      <StatusChip status={chips[current().status]} />
                      <Show when={current().source}>
                        {(source) => <span class={styles.note}>{sources[source()]}</span>}
                      </Show>
                    </div>
                    <Show when={current().status === "expired"}>
                      <div class={styles.notice}>
                        <Alert tone="warning" title="로그인이 만료됐어요">
                          YouTube가 이 로그인을 더 받지 않아요. 다시 로그인하거나 새 쿠키 파일을
                          가져오세요.
                        </Alert>
                      </div>
                      <SignInButtons />
                    </Show>
                    <Show when={signedIn()}>
                      <section class={styles.section}>
                        <SectionHead note="플레이어, 채팅, 저장이 모두 이 채널로 YouTube를 써요">
                          활동할 채널
                        </SectionHead>
                        <Errored
                          fallback={(error, retry) => (
                            <Alert
                              tone="danger"
                              title="채널 목록을 불러오지 못했어요"
                              action={<Button onClick={retry}>다시 시도</Button>}
                            >
                              {String(error())}
                            </Alert>
                          )}
                        >
                          <Loading fallback={<p class={styles.note}>채널 목록 불러오는 중</p>}>
                            <div class={styles.field}>
                              <Select
                                label="채널"
                                labelHidden
                                value={chosen()}
                                options={options()}
                                disabled={busy()}
                                onChange={(value) => void choose(value)}
                              />
                            </div>
                          </Loading>
                        </Errored>
                      </section>
                    </Show>
                    <div class={styles.actions}>
                      <Button icon="refresh" disabled={busy()} onClick={() => void check()}>
                        지금 확인
                      </Button>
                      <Button variant="danger" disabled={busy()} onClick={() => void signOut()}>
                        로그아웃
                      </Button>
                    </div>
                  </>
                )}
              </Match>
            </Switch>
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}
