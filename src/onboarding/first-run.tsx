import type { JSX } from "@solidjs/web";
import {
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  Match,
  onSettled,
  Show,
  Switch,
} from "solid-js";
import type { AccountSource } from "../account/source";
import type { ChannelsSource } from "../channels/source";
import type {
  ArchiveIntent,
  ConflictKind,
  Connection,
  IdentityConflict,
  Leftover,
  LeftoverKind,
} from "../desktop/bindings";
import type { PlansSource } from "../downloads/plans";
import { bytes } from "../import/format";
import { Alert } from "../ui/components/alert";
import { BrandMark } from "../ui/components/brand";
import { Button } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { ErrorText } from "../ui/components/error-text";
import { Icon, type IconName } from "../ui/components/icon";
import { detailOf, reasonOf, reasons } from "./cause";
import { ArchiveConnected } from "./connection";
import { Setup } from "./setup";
import type { ArchiveSource } from "./source";
import { Window } from "./window";
import styles from "./first-run.module.css";

/**
 * Shows `children` once an Archive is open. Until then, asks for one. A new Archive goes through
 * [`Setup`] first.
 */
export function FirstRun(props: {
  source: ArchiveSource;
  account: AccountSource;
  channels: ChannelsSource;
  plans: PlansSource;
  children: JSX.Element;
}) {
  const [status, setStatus] = createSignal(() => props.source.status());
  const [busy, setBusy] = createSignal(false);
  const [failure, setFailure] = createSignal<string>();
  const [acknowledged, setAcknowledged] = createSignal(false);
  const [cleared, setCleared] = createSignal(false);
  const [settingUp, setSettingUp] = createSignal(false);
  const closed = createMemo(() => {
    const current = status();
    return current.kind === "closed" ? current : undefined;
  });
  /** Why the chosen Archive did not open. */
  const obstacle = createMemo(() => {
    const current = closed();
    return current?.chosen ? current.problem : undefined;
  });
  /** Why the folder just picked did not open, or the last choice cannot be read. */
  const refusal = createMemo(() => {
    const current = closed();
    return current?.refused ?? (current?.chosen ? undefined : current?.problem);
  });
  /** What the background threads last found, once they looked after the status. */
  const [found, setFound] = createSignal<Connection>();
  const link = () => {
    const current = status();
    return current.kind === "open" ? (found() ?? current) : undefined;
  };
  // The background threads look at the Archive's folder. This only shows what they found.
  onSettled(() => {
    const timer = setInterval(async () => {
      if (status().kind !== "open") return;
      try {
        setFound(await props.source.connection());
      } catch {
        // The next tick asks again.
      }
    }, 15_000);
    return () => clearInterval(timer);
  });
  const connection = {
    connected: () => link()?.connected ?? true,
    away() {
      const away = link()?.away;
      return away && away !== "other" ? reasons[away] : undefined;
    },
    async relocate() {
      const folder = await props.source.pick();
      if (folder) await props.source.relocate(folder);
    },
  };
  /** The open Archive, until the person moves past what opening it found. */
  const report = createMemo(() => {
    const current = status();
    if (current.kind !== "open" || acknowledged()) return undefined;
    const staging = current.staging;
    const found =
      current.conflicts.length > 0 ||
      staging.kind === "unreadable" ||
      staging.leftovers.length > 0 ||
      cleared();
    return found ? current : undefined;
  });
  const leftovers = createMemo(() => {
    const staging = report()?.staging;
    return staging?.kind === "read" && staging.leftovers.length ? staging.leftovers : undefined;
  });
  const unreadable = createMemo(() => {
    const staging = report()?.staging;
    return staging?.kind === "unreadable" ? staging.detail : undefined;
  });
  async function attempt(run: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    setFailure(undefined);
    try {
      await run();
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(false);
    }
  }
  const choose = (intent: ArchiveIntent) =>
    attempt(async () => {
      const picked = await props.source.pick();
      if (!picked) return;
      const next = await props.source.choose(picked, intent);
      setStatus(next);
      setSettingUp(intent === "create" && next.kind === "open");
    });
  const reopen = () => attempt(async () => void setStatus(await props.source.reopen()));
  /** Deletes the leftovers that the report shows, once the person confirms. */
  async function clear(entries: Leftover[]) {
    if (busy()) return;
    const agreed = await confirm({
      title: "남은 파일을 지울까요?",
      description:
        "다시 받거나 다시 가져올 수 있는 파일이에요. 지금 진행 중인 저장과 가져오기의 파일은 지우지 않아요.",
      detail: `${entries.length}개, ${bytes(total(entries))}`,
      confirmLabel: "지우기",
      danger: true,
    });
    if (!agreed) return;
    await attempt(async () => {
      setStatus(await props.source.clear(entries.map((entry) => entry.name)));
      setCleared(true);
    });
  }
  const Create = () => (
    <Choice
      icon="add"
      title="새 아카이브 만들기"
      disabled={busy()}
      onClick={() => void choose("create")}
    >
      빈 폴더를 골라 새로 만들어요.
    </Choice>
  );
  return (
    <Errored
      fallback={(error, retry) => (
        <Window>
          <div class={styles.banner}>
            <Alert
              tone="danger"
              title="아카이브 상태를 불러오지 못했어요"
              action={
                <Button icon="refresh" onClick={retry}>
                  다시 시도
                </Button>
              }
            >
              <ErrorText error={error()} />
            </Alert>
          </div>
        </Window>
      )}
    >
      <Loading fallback={<Window />}>
        <Switch fallback={<ArchiveConnected value={connection}>{props.children}</ArchiveConnected>}>
          <Match when={closed()}>
            {(current) => (
              <Window>
                <Show
                  when={current().chosen}
                  fallback={
                    <>
                      <BrandMark size={44} />
                      <h1 class={styles.title}>Fermata 시작하기</h1>
                      <p class={styles.lead}>
                        영상과 메타데이터를 보관할 아카이브 폴더를 정하세요. 다음 실행부터 이
                        아카이브를 바로 열어요.
                      </p>
                    </>
                  }
                >
                  {(chosen) => (
                    <>
                      <BrandMark size={44} />
                      <h1 class={styles.title}>아카이브에 연결할 수 없어요</h1>
                      <div class={styles.lead}>
                        <p class={styles.chosen}>{chosen()}</p>
                        <Show when={obstacle()}>
                          {(found) => (
                            <>
                              <p>{reasonOf(found())}</p>
                              <Show when={detailOf(found())}>
                                {(detail) => <p class={styles.detail}>{detail()}</p>}
                              </Show>
                            </>
                          )}
                        </Show>
                      </div>
                    </>
                  )}
                </Show>
                <Show when={refusal()}>
                  {(refused) => (
                    <div class={styles.banner}>
                      <Alert tone="danger" title="아카이브를 열지 못했어요">
                        <Show when={refused().folder}>
                          {(folder) => (
                            <>
                              {folder()}
                              <br />
                            </>
                          )}
                        </Show>
                        {reasonOf(refused())}
                        <Show when={detailOf(refused())}>
                          {(detail) => (
                            <>
                              <br />
                              {detail()}
                            </>
                          )}
                        </Show>
                      </Alert>
                    </div>
                  )}
                </Show>
                <Show when={failure()}>
                  {(message) => (
                    <div class={styles.banner}>
                      <Alert tone="danger" title="요청을 처리하지 못했어요">
                        <ErrorText error={message()} />
                      </Alert>
                    </div>
                  )}
                </Show>
                <div class={styles.choices} aria-busy={busy() ? "true" : undefined}>
                  <Show
                    when={current().chosen}
                    fallback={
                      <>
                        <Create />
                        <Choice
                          icon="folder"
                          title="기존 아카이브 열기"
                          disabled={busy()}
                          onClick={() => void choose("open")}
                        >
                          archive.json이 있는 폴더를 열어요. 백업에서 되살린 아카이브도 여기서
                          열어요.
                        </Choice>
                      </>
                    }
                  >
                    <>
                      <Choice
                        icon="refresh"
                        title="다시 연결"
                        disabled={busy()}
                        onClick={() => void reopen()}
                      >
                        같은 위치를 다시 확인해요.
                      </Choice>
                      <Choice
                        icon="folder"
                        title="다른 위치에서 열기"
                        disabled={busy()}
                        onClick={() => void choose("open")}
                      >
                        폴더를 옮겼다면 새 위치를 고르세요.
                      </Choice>
                      <Create />
                    </>
                  </Show>
                </div>
              </Window>
            )}
          </Match>
          <Match when={settingUp()}>
            <Setup
              account={props.account}
              channels={props.channels}
              plans={props.plans}
              onDone={() => setSettingUp(false)}
            />
          </Match>
          <Match when={report()}>
            {(current) => (
              <Window>
                <Show when={current().conflicts.length}>
                  <div class={styles.banner}>
                    <Alert tone="warning" title="겹치는 기록이 있어요">
                      ID가 같은 폴더는 하나만 남을 때까지 목록에 나오지 않아요. YouTube 소스가 같은
                      기록은 각자 목록에 남아요.
                    </Alert>
                  </div>
                  <ul class={styles.list}>
                    <For each={current().conflicts}>
                      {(conflict) => <Conflict conflict={conflict} />}
                    </For>
                  </ul>
                </Show>
                <Switch>
                  <Match when={unreadable()}>
                    {(detail) => (
                      <div class={styles.banner}>
                        <Alert tone="danger" title="staging 폴더를 읽지 못했어요">
                          <ErrorText error={detail()} />
                        </Alert>
                      </div>
                    )}
                  </Match>
                  <Match when={leftovers()}>
                    {(entries) => (
                      <>
                        <div class={styles.banner}>
                          <Alert
                            tone="warning"
                            title="중단된 작업의 파일이 남아 있어요"
                            action={
                              <Button
                                icon="trash"
                                variant="danger"
                                disabled={busy()}
                                onClick={() => void clear(entries())}
                              >
                                비우기
                              </Button>
                            }
                          >
                            저장이나 가져오기 도중 앱이 종료되어 staging 폴더에 남은 파일이에요.
                            비우기 전에는 그대로 둬요.
                          </Alert>
                        </div>
                        <ul class={styles.list}>
                          <For each={entries()}>
                            {(leftover) => <LeftoverRow leftover={leftover} />}
                          </For>
                        </ul>
                        <p class={styles.total}>
                          <span>합계</span>
                          <span>{bytes(total(entries()))}</span>
                        </p>
                      </>
                    )}
                  </Match>
                  <Match when={cleared()}>
                    <div class={styles.banner}>
                      <Alert tone="info" title="남은 파일을 비웠어요">
                        staging 폴더에 남은 파일이 없어요.
                      </Alert>
                    </div>
                  </Match>
                </Switch>
                <Show when={failure()}>
                  {(message) => (
                    <div class={styles.banner}>
                      <Alert tone="danger" title="요청을 처리하지 못했어요">
                        <ErrorText error={message()} />
                      </Alert>
                    </div>
                  )}
                </Show>
                <p class={styles.root}>{current().root}</p>
                <Button variant="primary" onClick={() => setAcknowledged(true)}>
                  계속
                </Button>
              </Window>
            )}
          </Match>
        </Switch>
      </Loading>
    </Errored>
  );
}

function Choice(props: {
  icon: IconName;
  title: string;
  disabled: boolean;
  onClick: () => void;
  children: JSX.Element;
}) {
  return (
    <button type="button" class={styles.choice} disabled={props.disabled} onClick={props.onClick}>
      <span class={styles.tile}>
        <Icon name={props.icon} size={20} />
      </span>
      <span class={styles.text}>
        <strong>{props.title}</strong>
        <span>{props.children}</span>
      </span>
    </button>
  );
}

const conflictLabels: Record<ConflictKind, string> = {
  channel: "채널 ID",
  item: "항목 ID",
  channelSource: "YouTube 채널",
  itemSource: "YouTube 영상",
};

function Conflict(props: { conflict: IdentityConflict }) {
  return (
    <li class={styles.row}>
      <p>
        {conflictLabels[props.conflict.kind]} <code>{props.conflict.id}</code>
      </p>
      <ul>
        <For each={props.conflict.folders}>{(folder) => <li>{folder}</li>}</For>
      </ul>
    </li>
  );
}

const leftoverLabels: Record<LeftoverKind, string> = {
  media: "미디어 파일",
  folder: "저장하던 폴더",
  file: "기타 파일",
};

function LeftoverRow(props: { leftover: Leftover }) {
  return (
    <li class={[styles.row, styles.leftover]}>
      <span class={styles.text}>
        <strong>{leftoverLabels[props.leftover.kind]}</strong>
        <span>{props.leftover.name}</span>
      </span>
      <span class={styles.size}>{bytes(props.leftover.size)}</span>
    </li>
  );
}

function total(entries: Leftover[]) {
  return entries.reduce((sum, entry) => sum + entry.size, 0);
}
