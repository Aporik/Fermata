import { createMemo, createSignal, Errored, For, Loading, refresh, Repeat, Show } from "solid-js";
import type { TrashEntryDto } from "../desktop/bindings";
import { bytes } from "../import/format";
import { daysLeft, origins, trashReasons } from "../live/describe";
import type { LiveSource } from "../live/source";
import { Alert } from "../ui/components/alert";
import { Button, ButtonPlace } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { SectionHead } from "../ui/components/heading";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import styles from "./settings-screen.module.css";

/** The Archive's `trash/`: discarded versions to restore, and the button that empties it. */
export function TrashSection(props: {
  source: LiveSource;
  /** Restoring or deleting changed which files items list. */
  onChanged: () => void;
}) {
  const trash = createMemo(() => props.source.trash());
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  async function run(task: () => Promise<void>) {
    setBusy(true);
    setProblem(undefined);
    try {
      await task();
    } catch (error) {
      setProblem(String(error));
    } finally {
      setBusy(false);
      void refresh(trash);
      props.onChanged();
    }
  }
  async function empty(entries: TrashEntryDto[], size: number | null) {
    const agreed = await confirm({
      title: "휴지통을 비울까요?",
      description: "휴지통의 파일을 지금 지워요. 지운 파일은 복원할 수 없어요.",
      detail: size === null ? `${entries.length}개` : `${entries.length}개, ${bytes(size)}`,
      confirmLabel: "비우기",
      danger: true,
    });
    if (agreed) await run(() => props.source.deleteTrash(entries.map((entry) => entry.path)));
  }
  return (
    <section class={styles.section}>
      <Errored
        fallback={(error, retry) => (
          <>
            <SectionHead>휴지통</SectionHead>
            <div class={styles.problem}>
              <Alert
                tone="danger"
                title="휴지통을 읽지 못했어요"
                action={<Button onClick={retry}>다시 시도</Button>}
              >
                <ErrorText error={error()} />
              </Alert>
            </div>
          </>
        )}
      >
        <Loading
          fallback={
            <>
              <Head />
              <div
                class={[styles.entries, skeleton.place]}
                role="status"
                aria-label="휴지통 불러오는 중"
              >
                <Repeat count={2}>
                  {() => (
                    <div class={styles.entry} aria-hidden="true">
                      <span class={styles.text}>
                        <strong>
                          <Bar width="40%" />
                        </strong>
                        <span>
                          <Bar width="60%" />
                        </span>
                      </span>
                      <ButtonPlace icon="reset" size="sm">
                        복원
                      </ButtonPlace>
                    </div>
                  )}
                </Repeat>
              </div>
            </>
          }
        >
          <Head
            size={trash().entries.length ? total(trash().size) : undefined}
            onEmpty={
              busy() || !trash().entries.length
                ? undefined
                : () => void empty(trash().entries, trash().size)
            }
          />
          <Show when={problem()}>
            {(message) => (
              <div class={styles.problem}>
                <Alert
                  tone="danger"
                  title="요청을 처리하지 못했어요"
                  action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
                >
                  <ErrorText error={message()} />
                </Alert>
              </div>
            )}
          </Show>
          <Show
            when={trash().entries.length}
            fallback={
              <div class={styles.empty}>
                <Empty icon="trash" title="휴지통이 비어 있어요">
                  삭제한 영상은 7일 동안 여기에 있어요.
                </Empty>
              </div>
            }
          >
            <ul class={styles.entries}>
              <For each={trash().entries} keyed={(entry) => entry.path}>
                {(entry) => (
                  <TrashRow
                    entry={entry()}
                    busy={busy()}
                    onRestore={(item, version) =>
                      void run(() => props.source.restore(item, version))
                    }
                  />
                )}
              </For>
            </ul>
          </Show>
        </Loading>
      </Errored>
    </section>
  );
}

function Head(props: {
  /** How much the trash holds. */
  size?: string;
  /** Absent while there is nothing to empty. */
  onEmpty?: () => void;
}) {
  return (
    <>
      <SectionHead
        note={props.size}
        action={
          <Button
            icon="trash"
            variant="danger"
            disabled={!props.onEmpty}
            onClick={() => props.onEmpty?.()}
          >
            휴지통 비우기
          </Button>
        }
      >
        휴지통
      </SectionHead>
      <p class={styles.note}>
        삭제한 영상과, 라이브 항목에서 새 버전이나 발췌가 대신하게 된 파일을 여기로 옮겨요. 7일이
        지나면 지우고, 그 전에는 복원할 수 있어요.
      </p>
    </>
  );
}

function TrashRow(props: {
  entry: TrashEntryDto;
  busy: boolean;
  onRestore: (item: string, version: string) => void;
}) {
  const restorable = () => {
    const { item, version, title } = props.entry;
    return item && version && title !== null ? { item, version: version.version } : undefined;
  };
  const facts = () => {
    const version = props.entry.version;
    if (!version) return "항목에 속하지 않은 파일 · 직접 지울 때까지 보관";
    return [
      origins[version.origin],
      trashReasons[version.reason],
      version.expires ? left(daysLeft(version.expires)) : "직접 지울 때까지 보관",
    ].join(" · ");
  };
  return (
    <li class={styles.entry}>
      <span class={styles.text}>
        <strong>{props.entry.title ?? props.entry.path}</strong>
        <span>{facts()}</span>
      </span>
      <Show when={props.entry.size !== null}>
        <span class={styles.size}>{bytes(props.entry.size ?? 0)}</span>
      </Show>
      <Show when={restorable()}>
        {(target) => (
          <Button
            size="sm"
            icon="reset"
            disabled={props.busy}
            onClick={() => props.onRestore(target().item, target().version)}
          >
            복원
          </Button>
        )}
      </Show>
    </li>
  );
}

function total(size: number | null) {
  return size === null ? undefined : bytes(size);
}

function left(days: number) {
  return days ? `${days}일 뒤 삭제` : "곧 삭제";
}
