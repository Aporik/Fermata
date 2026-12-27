import { RadioGroup } from "@ui-sdk/solid/radio";
import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, Errored, For, Loading, refresh, Repeat, Show } from "solid-js";
import type {
  AccountDto,
  AccountSourceDto,
  AccountStatusDto,
  YoutubeChannelDto,
} from "../desktop/bindings";
import type { ControlId } from "../settings/target";
import { Avatar, AvatarPlace } from "../ui/components/avatar";
import { Button, IconButton } from "../ui/components/button";
import { Failed } from "../ui/components/failed";
import { Menu, MenuItem } from "../ui/components/menu";
import { RadioRow } from "../ui/components/radio-row";
import { Read } from "../ui/components/read";
import { SettingBox, SettingGroup, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import type { Account, AccountTask } from "./account";
import styles from "./account-controls.module.css";

const titles: Record<AccountStatusDto, string> = {
  signedOut: "로그인하지 않았어요",
  signedIn: "로그인했어요",
  expired: "로그인이 만료됐어요",
  unknown: "로그인을 아직 확인하지 못했어요",
};

const sources: Record<AccountSourceDto, string> = {
  profile: "앱에서 로그인",
  file: "쿠키 파일로 로그인",
};

/** Stands for the Google account's own channel, which has no page ID. Brand page IDs are digits. */
const OWN = "own";

const SIGN_IN: ControlId = "setting-sign-in";

/** Another task than the button's own runs. Its own shows on the button, which keeps the focus. */
function others(account: Account, task: AccountTask) {
  const running = account.running();
  return running !== undefined && running !== task;
}

/** Signs in to YouTube, shows who is signed in, and picks the profile to act as. */
export function AccountControls(props: {
  account: Account;
  /** Saves that wait for a sign-in. */
  waiting?: number;
}) {
  return (
    <>
      <Show when={props.account.failure()}>
        {(message) => (
          <div class={styles.problem}>
            <Failed
              title="요청을 처리하지 못했어요"
              error={message()}
              onDismiss={() => props.account.dismiss()}
            />
          </div>
        )}
      </Show>
      <Read
        from={props.account.reading}
        failure="계정 상태를 불러오지 못했어요"
        loading={<AccountSkeleton />}
      >
        {(current) => (
          <Show
            when={props.account.signedIn()}
            fallback={
              <NoProfile account={props.account} current={current()} waiting={props.waiting} />
            }
          >
            <SignedIn account={props.account} current={current()} />
          </Show>
        )}
      </Read>
    </>
  );
}

function ProfileCard(props: {
  picture: JSX.Element;
  children: JSX.Element;
  actions?: JSX.Element;
}) {
  return (
    <div class={styles.card} data-setting-row="">
      {props.picture}
      <div class={styles.words}>{props.children}</div>
      <Show when={props.actions}>
        <div class={styles.actions}>{props.actions}</div>
      </Show>
    </div>
  );
}

function SessionButtons(props: { account: Account }) {
  return (
    <>
      <Button
        size="sm"
        icon="refresh"
        disabled={others(props.account, "check")}
        onClick={() => props.account.check()}
      >
        로그인 확인
      </Button>
      <Button
        size="sm"
        disabled={others(props.account, "signOut")}
        onClick={() => void props.account.signOut()}
      >
        로그아웃
      </Button>
    </>
  );
}

function SignOutMenu(props: { account: Account }) {
  return (
    <Menu
      align="end"
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          icon="more"
          label="더 보기"
          size="sm"
          variant="secondary"
          disabled={others(props.account, "signOut")}
        />
      )}
    >
      <MenuItem icon="signOut" onSelect={() => void props.account.signOut()}>
        로그아웃
      </MenuItem>
    </Menu>
  );
}

function SignInButtons(props: { account: Account }) {
  return (
    <>
      <Button
        size="sm"
        disabled={others(props.account, "importFile")}
        onClick={() => props.account.importFile()}
      >
        쿠키 파일 가져오기
      </Button>
      <Button
        id={SIGN_IN}
        size="sm"
        variant="primary"
        disabled={others(props.account, "signIn")}
        onClick={() => props.account.signIn()}
      >
        앱에서 로그인
      </Button>
    </>
  );
}

/** Nobody is known to be signed in: signed out, expired, or not checked yet. */
function NoProfile(props: { account: Account; current: AccountDto; waiting?: number }) {
  const status = () => props.current.status;
  return (
    <SettingBox>
      <ProfileCard
        picture={<AvatarPlace size="lg" icon="youtube" />}
        actions={
          <Show when={status() !== "unknown"} fallback={<SessionButtons account={props.account} />}>
            {/* The app never checks an expired sign-in again, so only signing out is left. */}
            <Show when={status() === "expired"}>
              <SignOutMenu account={props.account} />
            </Show>
            <SignInButtons account={props.account} />
          </Show>
        }
      >
        <span class={styles.name}>
          {status() === "signedOut" && props.waiting ? "로그인이 필요해요" : titles[status()]}
        </span>
        <Show when={props.waiting}>
          <span class={styles.note}>영상 {props.waiting}개를 다운로드하지 못하고 있어요.</span>
        </Show>
        <Show when={props.account.running() === "signIn"}>
          <span class={styles.note}>열린 창에서 로그인하세요.</span>
        </Show>
      </ProfileCard>
    </SettingBox>
  );
}

/** Who is signed in, or only that someone is while the channel is not known. */
function Identity(props: { channel?: YoutubeChannelDto; source: AccountSourceDto | null }) {
  const note = () =>
    [props.channel?.handle, props.source && sources[props.source]].filter(Boolean).join(" · ");
  return (
    <>
      <span class={styles.name}>{props.channel?.name ?? titles.signedIn}</span>
      <Show when={note()}>
        <span class={styles.note}>{note()}</span>
      </Show>
    </>
  );
}

function SignedIn(props: { account: Account; current: AccountDto }) {
  const channels = createMemo(() => props.account.channels());
  const selected = () => channels().find((channel) => channel.selected);
  return (
    <>
      <SettingBox>
        <ProfileCard
          picture={
            <Errored fallback={<AvatarPlace size="lg" icon="youtube" />}>
              <Loading fallback={<AvatarPlace size="lg" />}>
                <Show when={selected()} fallback={<AvatarPlace size="lg" icon="youtube" />}>
                  {(channel) => (
                    <Avatar name={channel().name} image={channel().photo ?? undefined} size="lg" />
                  )}
                </Show>
              </Loading>
            </Errored>
          }
          actions={<SessionButtons account={props.account} />}
        >
          <Errored fallback={<Identity source={props.current.source} />}>
            <Loading
              fallback={
                <>
                  <span class={[styles.name, skeleton.place]}>
                    <Bar width="140px" />
                  </span>
                  <span class={[styles.note, skeleton.place]}>
                    <Bar width="180px" />
                  </span>
                </>
              }
            >
              <Identity channel={selected()} source={props.current.source} />
            </Loading>
          </Errored>
        </ProfileCard>
      </SettingBox>
      <div class={styles.profiles}>
        <SettingGroup title="프로필 선택">
          <SettingBox>
            <Errored
              fallback={(_, retry) => (
                <SettingRow name="프로필 목록을 불러오지 못했어요">
                  <Button size="sm" onClick={retry}>
                    다시 시도
                  </Button>
                </SettingRow>
              )}
            >
              <Loading
                fallback={
                  <div class={skeleton.place} role="status" aria-label="프로필 목록 불러오는 중">
                    <Repeat count={2}>
                      {() => (
                        <SettingRow name={<Bar width="140px" />} note={<Bar width="90px" />} />
                      )}
                    </Repeat>
                  </div>
                }
              >
                <Profiles
                  account={props.account}
                  channels={channels()}
                  onChosen={() => refresh(channels)}
                />
              </Loading>
            </Errored>
          </SettingBox>
        </SettingGroup>
      </div>
    </>
  );
}

const valueOf = (channel: YoutubeChannelDto) => channel.pageId ?? OWN;

function Profiles(props: {
  account: Account;
  channels: YoutubeChannelDto[];
  /** Resolves once `channels` tells the choice. */
  onChosen: () => Promise<unknown>;
}) {
  /** Marks a choice while it is saved. */
  const [saving, setSaving] = createSignal<string>();
  const chosen = () => {
    const channel = props.channels.find(({ selected }) => selected);
    return channel ? valueOf(channel) : null;
  };
  async function choose(value: string) {
    setSaving(value);
    try {
      await props.account.choose(value === OWN ? null : value);
      await props.onChosen();
    } finally {
      setSaving(undefined);
    }
  }
  return (
    <RadioGroup
      aria-label="프로필 선택"
      value={saving() ?? chosen()}
      disabled={others(props.account, "choose")}
      // Unlike a disabled one, the row that was pressed keeps the focus.
      readOnly={saving() !== undefined}
      onValueChange={(value) => value && void choose(value)}
    >
      <For each={props.channels} keyed={valueOf}>
        {(channel) => (
          <RadioRow
            value={valueOf(channel())}
            picture={
              <Avatar name={channel().name} image={channel().photo ?? undefined} size="md" />
            }
            name={channel().name}
            note={channel().handle}
          />
        )}
      </For>
    </RadioGroup>
  );
}

function AccountSkeleton() {
  return (
    <div class={skeleton.place} role="status" aria-label="계정 상태 불러오는 중">
      <SettingBox>
        <ProfileCard picture={<AvatarPlace size="lg" />}>
          <span class={styles.name}>
            <Bar width="140px" />
          </span>
          <span class={styles.note}>
            <Bar width="220px" />
          </span>
        </ProfileCard>
      </SettingBox>
    </div>
  );
}
