import { createMemo, Errored, Loading, Match, refresh, Show, Switch } from "solid-js";
import type { AccountDto, AccountStatusDto } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Select, SelectPlace } from "../ui/components/select";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { type Status, StatusChip } from "../ui/components/status";
import { Read } from "../ui/components/read";
import type { ControlId } from "../settings/target";
import type { Account, AccountTask } from "./account";
import styles from "./account-controls.module.css";

const chips: Record<AccountStatusDto, Status> = {
  signedOut: "signedOut",
  signedIn: "signedIn",
  expired: "signInExpired",
  unknown: "unchecked",
};

/** Stands for the Google account's own channel, which has no page ID. Brand page IDs are digits. */
const OWN = "own";

const SIGN_IN: ControlId = "setting-sign-in";

/** Signs in to YouTube, shows whether the session still works, and picks the channel to act as. */
export function AccountControls(props: {
  account: Account;
  /** Saves that wait for a sign-in. */
  waiting?: number;
}) {
  /** Another task than the button's own runs. Its own shows on the button, which keeps the focus. */
  const others = (task: AccountTask) => {
    const running = props.account.running();
    return running !== undefined && running !== task;
  };
  const SessionButtons = () => (
    <>
      <Button
        size="sm"
        icon="refresh"
        disabled={others("check")}
        onClick={() => props.account.check()}
      >
        지금 확인
      </Button>
      <Button
        size="sm"
        variant="ghost"
        disabled={others("signOut")}
        onClick={() => void props.account.signOut()}
      >
        로그아웃
      </Button>
    </>
  );
  return (
    <>
      <Show when={props.account.failure()}>
        {(message) => (
          <div class={styles.problem}>
            <Alert
              tone="danger"
              title="요청을 처리하지 못했어요"
              action={<Button onClick={() => props.account.dismiss()}>닫기</Button>}
            >
              <ErrorText error={message()} />
            </Alert>
          </div>
        )}
      </Show>
      <Read
        from={props.account.reading}
        failure="계정 상태를 불러오지 못했어요"
        loading={<AccountSkeleton />}
      >
        {(current) => (
          <SettingBox>
            <SettingRow
              name={
                <StatusChip
                  status={
                    current().status === "signedOut" && props.waiting
                      ? "signInNeeded"
                      : chips[current().status]
                  }
                />
              }
              note={
                <>
                  <Show when={props.waiting}>영상 {props.waiting}개를 받지 못하고 있어요. </Show>
                  <AccountNote account={props.account} current={current()} />
                </>
              }
            >
              <Show
                when={current().status === "signedOut" || current().status === "expired"}
                fallback={<SessionButtons />}
              >
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={others("importFile")}
                  onClick={() => props.account.importFile()}
                >
                  쿠키 파일 가져오기
                </Button>
                <Button
                  id={SIGN_IN}
                  size="sm"
                  variant="primary"
                  icon="key"
                  disabled={others("signIn")}
                  onClick={() => props.account.signIn()}
                >
                  앱에서 로그인
                </Button>
              </Show>
            </SettingRow>
            <Show when={current().status === "expired"}>
              <SettingRow name="만료된 로그인" note="로그아웃하면 앱에 남은 로그인 정보를 지워요.">
                <SessionButtons />
              </SettingRow>
            </Show>
            <Show when={props.account.signedIn()}>
              <ActingChannel account={props.account} />
            </Show>
          </SettingBox>
        )}
      </Read>
    </>
  );
}

function AccountNote(props: { account: Account; current: AccountDto }) {
  return (
    <Switch>
      <Match when={props.account.running() === "signIn"}>
        열린 창에서 로그인하세요. YouTube가 로그인을 받으면 창이 저절로 닫혀요.
      </Match>
      <Match when={props.current.status === "signedOut"}>
        멤버십 영상과 연령 제한 영상을 저장할 때만 로그인 정보를 써요.
      </Match>
      <Match when={props.current.status === "expired"}>
        YouTube가 이 로그인을 더 받지 않아요. 다시 로그인하거나 새 쿠키 파일을 가져오세요.
      </Match>
      <Match when={props.current.source === "profile"}>앱에서 로그인했어요.</Match>
      <Match when={props.current.source === "file"}>쿠키 파일을 가져왔어요.</Match>
    </Switch>
  );
}

function ActingChannel(props: { account: Account }) {
  const channels = createMemo(() => props.account.channels());
  async function choose(value: string) {
    await props.account.choose(value === OWN ? null : value);
    await refresh(channels);
  }
  return (
    <SettingRow name="활동할 채널" note="플레이어, 채팅, 저장이 모두 이 채널로 YouTube를 써요.">
      <Errored
        fallback={(_, retry) => (
          <>
            <span class={styles.unread}>채널 목록을 불러오지 못했어요</span>
            <Button size="sm" onClick={retry}>
              다시 시도
            </Button>
          </>
        )}
      >
        <Loading
          fallback={
            <span class={skeleton.place} role="status" aria-label="채널 목록 불러오는 중">
              <SelectPlace />
            </span>
          }
        >
          <Select
            label="활동할 채널"
            labelHidden
            value={channels().find((channel) => channel.selected)?.pageId ?? OWN}
            options={channels().map(({ name, pageId }) => ({ value: pageId ?? OWN, label: name }))}
            disabled={props.account.running() !== undefined}
            onChange={(value) => void choose(value)}
          />
        </Loading>
      </Errored>
    </SettingRow>
  );
}

function AccountSkeleton() {
  return (
    <div class={skeleton.place} role="status" aria-label="계정 상태 불러오는 중">
      <SettingBox>
        <SettingRow name={<Bar width="80px" />} note={<Bar width="320px" />} />
      </SettingBox>
    </div>
  );
}
