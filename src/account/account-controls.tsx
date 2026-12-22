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
import { Button, ButtonPlace } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { ErrorText } from "../ui/components/error-text";
import { SectionHead } from "../ui/components/heading";
import { Select, SelectPlace } from "../ui/components/select";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { type Status, StatusChip } from "../ui/components/status";
import type { AccountSource } from "./source";
import styles from "./account-controls.module.css";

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

/** The YouTube account of this install, kept up to date, and what can be done with it. */
export function createAccount(source: () => AccountSource) {
  const [account, setAccount] = createSignal(() => source().status());
  const [busy, setBusy] = createSignal(false);
  const [signingIn, setSigningIn] = createSignal(false);
  const [failure, setFailure] = createSignal<string>();
  const signedIn = createMemo(() => account().status === "signedIn");
  const channels = createMemo(() => (signedIn() ? source().channels() : []));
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
        await source().signIn();
      } finally {
        setSigningIn(false);
      }
    });
  const importFile = () => run(() => source().importFile());
  const check = () => run(async () => receive(await source().check()));
  const choose = (value: string) =>
    run(async () => {
      await source().choose(value === OWN ? null : value);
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
    if (agreed) await run(() => source().signOut());
  }
  onSettled(() => {
    let disposed = false;
    let heard = false;
    let stop: (() => void) | undefined;
    // Reads the status again once subscribed, so a change between the first read and the
    // subscription is not lost.
    void source()
      .subscribe((next) => {
        if (disposed) return;
        heard = true;
        receive(next);
      })
      .then(async (unsubscribe) => {
        if (disposed) return unsubscribe();
        stop = unsubscribe;
        const current = await source().status();
        if (!disposed && !heard) receive(current);
      })
      .catch((error: unknown) => setFailure(String(error)));
    return () => {
      disposed = true;
      stop?.();
    };
  });
  return {
    account,
    signedIn,
    options,
    chosen,
    busy,
    signingIn,
    failure,
    dismiss: () => setFailure(undefined),
    signIn,
    importFile,
    check,
    choose,
    signOut,
  };
}

/** Signs in to YouTube, shows whether the session still works, and picks the channel to act as. */
export function AccountControls(props: { state: ReturnType<typeof createAccount> }) {
  const SignInButtons = () => (
    <div class={styles.actions}>
      <Button
        variant="primary"
        icon="key"
        disabled={props.state.busy()}
        onClick={() => void props.state.signIn()}
      >
        앱에서 로그인
      </Button>
      <Button
        icon="fileText"
        disabled={props.state.busy()}
        onClick={() => void props.state.importFile()}
      >
        쿠키 파일 가져오기
      </Button>
    </div>
  );
  return (
    <>
      <Show when={props.state.failure()}>
        {(message) => (
          <div class={styles.notice}>
            <Alert
              tone="danger"
              title="요청을 처리하지 못했어요"
              action={<Button onClick={() => props.state.dismiss()}>닫기</Button>}
            >
              <ErrorText error={message()} />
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
            <ErrorText error={error()} />
          </Alert>
        )}
      >
        <Loading
          fallback={
            <div class={skeleton.place} role="status" aria-label="계정 상태 불러오는 중">
              <div class={styles.lead}>
                <Bar width="320px" />
              </div>
              <div class={styles.actions}>
                <ButtonPlace icon="key">앱에서 로그인</ButtonPlace>
                <ButtonPlace icon="fileText">쿠키 파일 가져오기</ButtonPlace>
              </div>
            </div>
          }
        >
          <Show when={props.state.signingIn() && !props.state.signedIn()}>
            <div class={styles.notice}>
              <Alert tone="info" title="열린 창에서 로그인하세요">
                YouTube가 로그인을 받으면 창이 저절로 닫혀요.
              </Alert>
            </div>
          </Show>
          <Switch>
            <Match when={props.state.account().status === "signedOut"}>
              <p class={styles.lead}>
                멤버십 영상과 연령 제한 영상을 저장할 때만 로그인 정보를 써요.
              </p>
              <SignInButtons />
            </Match>
            <Match when={props.state.account().status !== "signedOut" && props.state.account()}>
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
                  <Show when={props.state.signedIn()}>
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
                            <ErrorText error={error()} />
                          </Alert>
                        )}
                      >
                        <Loading
                          fallback={
                            <div
                              class={[styles.field, skeleton.place]}
                              role="status"
                              aria-label="채널 목록 불러오는 중"
                            >
                              <SelectPlace />
                            </div>
                          }
                        >
                          <div class={styles.field}>
                            <Select
                              label="채널"
                              labelHidden
                              value={props.state.chosen()}
                              options={props.state.options()}
                              disabled={props.state.busy()}
                              onChange={(value) => void props.state.choose(value)}
                            />
                          </div>
                        </Loading>
                      </Errored>
                    </section>
                  </Show>
                  <div class={styles.actions}>
                    <Button
                      icon="refresh"
                      disabled={props.state.busy()}
                      onClick={() => void props.state.check()}
                    >
                      지금 확인
                    </Button>
                    <Button
                      variant="danger"
                      disabled={props.state.busy()}
                      onClick={() => void props.state.signOut()}
                    >
                      로그아웃
                    </Button>
                  </div>
                </>
              )}
            </Match>
          </Switch>
        </Loading>
      </Errored>
    </>
  );
}
