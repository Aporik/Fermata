import { For, Repeat, Show } from "solid-js";
import type { TrashDto, TrashEntryDto } from "../desktop/bindings";
import { bytes } from "../import/format";
import { origins, trashReasons } from "../live/describe";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { Read } from "../ui/components/read";
import styles from "./panes.module.css";
import type { SettingsState } from "./state";
import { deletion, describeTrash, type Trash } from "./trash";

/** The Archive's discarded files, with the one that goes first on top. */
export function TrashPane(props: { state: SettingsState }) {
  const trash = () => props.state.trash;
  return (
    <Read
      from={trash().reading}
      failure="휴지통을 읽지 못했어요"
      loading={
        <div class={skeleton.place} role="status" aria-label="휴지통 불러오는 중">
          <SettingBox>
            <Repeat count={3}>
              {() => <SettingRow name={<Bar width="180px" />} note={<Bar width="280px" />} />}
            </Repeat>
          </SettingBox>
        </div>
      }
    >
      {(found) => (
        <Show
          when={found().entries.length}
          fallback={
            <Empty icon="trash" title="휴지통이 비어 있어요">
              삭제한 영상은 7일 동안 여기에 있어요.
            </Empty>
          }
        >
          <p class={styles.lead}>
            삭제한 영상과, 라이브 항목에서 새 버전이나 발췌가 대신하게 된 파일을 여기로 옮겨요.
            7일이 지나면 지우고, 그 전에는 복원할 수 있어요.
          </p>
          <SettingBox>
            <SettingRow name={describeTrash(found())} note={soonest(found())}>
              <Button
                size="sm"
                icon="trash"
                disabled={trash().running() !== undefined}
                onClick={() => void trash().empty(found())}
              >
                휴지통 비우기
              </Button>
            </SettingRow>
          </SettingBox>
          <div class={styles.files}>
            <SettingBox>
              <For each={found().entries} keyed={(entry) => entry.path}>
                {(entry) => <TrashRow trash={trash()} entry={entry()} />}
              </For>
            </SettingBox>
          </div>
        </Show>
      )}
    </Read>
  );
}

function soonest({ entries }: TrashDto) {
  const expires = entries[0]?.version?.expires;
  return expires ? `가장 이른 파일은 ${deletion(expires)}` : "직접 지울 때까지 보관";
}

function TrashRow(props: { trash: Trash; entry: TrashEntryDto }) {
  const restorable = () => {
    const { item, version, title } = props.entry;
    return item && version && title !== null ? { item, version: version.version } : undefined;
  };
  /** This row's own restore shows on its button, which keeps the focus. */
  const others = () => ![undefined, props.entry.path].includes(props.trash.running());
  const facts = () => {
    const version = props.entry.version;
    if (!version) return "항목에 속하지 않은 파일 · 직접 지울 때까지 보관";
    return [
      origins[version.origin],
      trashReasons[version.reason],
      version.expires ? deletion(version.expires) : "직접 지울 때까지 보관",
    ].join(" · ");
  };
  return (
    <SettingRow
      name={<span class={styles.cut}>{props.entry.title ?? props.entry.path}</span>}
      note={facts()}
    >
      <Show when={props.entry.size !== null}>
        <span class={styles.size}>{bytes(props.entry.size ?? 0)}</span>
      </Show>
      <span class={styles.act}>
        <Show when={restorable()}>
          {(target) => (
            <Button
              size="sm"
              icon="reset"
              disabled={others()}
              onClick={() => props.trash.restore(props.entry.path, target().item, target().version)}
            >
              복원
            </Button>
          )}
        </Show>
      </span>
    </SettingRow>
  );
}
