import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, For, Loading, Match, Show, Switch } from "solid-js";
import type { ArchiveIntent, ConflictKind, IdentityConflict } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { BrandMark } from "../ui/components/brand";
import { Button } from "../ui/components/button";
import { Icon, type IconName } from "../ui/components/icon";
import { Panel } from "../ui/layout/panel";
import type { ArchiveSource } from "./source";
import styles from "./first-run.module.css";

/** Shows `children` once an Archive is open. Until then, asks for one. */
export function FirstRun(props: { source: ArchiveSource; children: JSX.Element }) {
  const [status, setStatus] = createSignal(() => props.source.status());
  const [busy, setBusy] = createSignal(false);
  const [failure, setFailure] = createSignal<string>();
  const [acknowledged, setAcknowledged] = createSignal(false);
  const closed = createMemo(() => {
    const current = status();
    return current.kind === "closed" ? current : undefined;
  });
  const conflicts = createMemo(() => {
    const current = status();
    return current.kind === "open" && current.conflicts.length && !acknowledged()
      ? current
      : undefined;
  });
  async function choose(intent: ArchiveIntent, folder?: string | null) {
    if (busy()) return;
    setBusy(true);
    setFailure(undefined);
    try {
      const picked = folder ?? (await props.source.pick());
      if (picked) setStatus(await props.source.choose(picked, intent));
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(false);
    }
  }
  const Retry = (retry: { folder: string | null }) => (
    <Show when={retry.folder}>
      {(folder) => (
        <Button icon="refresh" disabled={busy()} onClick={() => void choose("open", folder())}>
          다시 시도
        </Button>
      )}
    </Show>
  );
  return (
    <Loading fallback={null}>
      <Switch fallback={props.children}>
        <Match when={closed()}>
          {(current) => (
            <Window>
              <BrandMark size={44} />
              <h1 class={styles.title}>Fermata 시작하기</h1>
              <p class={styles.lead}>
                영상과 메타데이터를 보관할 아카이브 폴더를 정하세요. 다음 실행부터 이 아카이브를
                바로 열어요.
              </p>
              <Show
                when={current().disconnected && current().chosen}
                fallback={
                  <Show when={failure() ?? current().problem}>
                    {(message) => (
                      <Alert
                        tone="danger"
                        title="아카이브를 열지 못했어요"
                        action={<Retry folder={current().chosen} />}
                      >
                        {message()}
                      </Alert>
                    )}
                  </Show>
                }
              >
                {(chosen) => (
                  <Alert
                    tone="warning"
                    title="아카이브가 연결되어 있지 않아요"
                    action={<Retry folder={chosen()} />}
                  >
                    {chosen()}에 연결한 뒤 다시 시도하거나 다른 위치를 고르세요.
                  </Alert>
                )}
              </Show>
              <div class={styles.choices} aria-busy={busy() ? "true" : undefined}>
                <Choice
                  icon="add"
                  title="새 아카이브 만들기"
                  disabled={busy()}
                  onClick={() => void choose("create")}
                >
                  빈 폴더를 골라 새로 만들어요.
                </Choice>
                <Choice
                  icon="folder"
                  title="기존 아카이브 열기"
                  disabled={busy()}
                  onClick={() => void choose("open")}
                >
                  archive.json이 있는 폴더를 열어요. 백업에서 되살린 아카이브도 여기서 열어요.
                </Choice>
              </div>
            </Window>
          )}
        </Match>
        <Match when={conflicts()}>
          {(current) => (
            <Window>
              <Alert tone="warning" title="같은 ID를 쓰는 기록이 있어요">
                아래 폴더들은 하나만 남을 때까지 목록에 나오지 않아요.
              </Alert>
              <ul class={styles.conflicts}>
                <For each={current().conflicts}>
                  {(conflict) => <Conflict conflict={conflict} />}
                </For>
              </ul>
              <p class={styles.root}>{current().root}</p>
              <Button variant="primary" onClick={() => setAcknowledged(true)}>
                계속
              </Button>
            </Window>
          )}
        </Match>
      </Switch>
    </Loading>
  );
}

function Window(props: { children: JSX.Element }) {
  return (
    <div class={styles.window}>
      <Panel>
        <div class={styles.content}>{props.children}</div>
      </Panel>
    </div>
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
    <li class={styles.conflict}>
      <p>
        {conflictLabels[props.conflict.kind]} <code>{props.conflict.id}</code>
      </p>
      <ul>
        <For each={props.conflict.folders}>{(folder) => <li>{folder}</li>}</For>
      </ul>
    </li>
  );
}
