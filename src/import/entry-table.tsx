import { For, Show, Switch, Match } from "solid-js";
import attachment from "remixicon/icons/Editor/attachment-2.svg?raw";
import lock from "remixicon/icons/System/lock-line.svg?raw";
import type { ImportStatus } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Icon } from "../ui/components/icon";
import { StatusChip } from "../ui/components/status";
import { Tooltip } from "../ui/components/tooltip";
import { bytes, fileName, mediaIcon, published, skipReason } from "./format";
import { failures, type Row } from "./plan";
import styles from "./entry-table.module.css";

export function Failure(props: { status: Extract<ImportStatus, { state: "failed" }> }) {
  return (
    <div class={styles.failure}>
      <StatusChip status="failed" />{" "}
      <ErrorText error={props.status.detail} text={failures[props.status.reason]} />
    </div>
  );
}

export function Check(props: {
  label: string;
  checked: boolean;
  partial?: boolean;
  disabled?: boolean;
  onPick: (shift: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-label={props.label}
      aria-checked={props.partial ? "mixed" : props.checked ? "true" : "false"}
      disabled={props.disabled}
      class={styles.check}
      onClick={(e) => props.onPick(e.shiftKey)}
    >
      <Show when={props.checked || props.partial}>
        <Icon size={14} name={props.partial ? "minimize" : "check"} />
      </Show>
    </button>
  );
}
export function selectable(row: Row) {
  return row.entry && row.category !== "skipped" ? row.entry : undefined;
}
export function EntryTable(props: {
  rows: Row[];
  selected: Set<number>;
  scanning: boolean;
  onPick: (id: number, shift: boolean) => void;
  onMove: (row: Row, anchor: HTMLElement) => void;
  onRestore: (id: number) => void;
  onOpen?: (item: string) => void;
}) {
  return (
    <For each={props.rows} keyed={(row) => row.key}>
      {(row) => {
        const entry = () => row().entry;
        const files = () => entry()?.sidecars ?? [];
        const meta = () => {
          const e = entry();
          return e
            ? [bytes(e.size), published(e.published).slice(0, 10), fileName(e.media)]
                .filter(Boolean)
                .join(" · ")
            : row().path;
        };
        const selected = () => props.selected.has(entry()?.id ?? -1);
        const canPick = () => !props.onOpen && !props.scanning && selectable(row());
        const failed = () => {
          const s = row().status;
          return s?.state === "failed" ? s : undefined;
        };
        const item = () => {
          const s = row().status;
          return s?.state === "done" ? s.item : undefined;
        };
        const blocked = () => row().category === "unassigned";
        return (
          <div class={styles.row} data-selected={selected() ? "" : undefined}>
            <Show when={!props.onOpen}>
              <div>
                <Show when={canPick()}>
                  {(e) => (
                    <Check
                      label={row().title + " 선택"}
                      checked={selected()}
                      onPick={(shift) => props.onPick(e().id, shift)}
                    />
                  )}
                </Show>
              </div>
            </Show>
            <div class={styles.file}>
              <Icon name={entry() ? mediaIcon(row().path) : "fileText"} size={19} />
              <div
                class={styles.text}
                title={[row().path, published(entry()?.published ?? null)]
                  .filter(Boolean)
                  .join(" · ")}
              >
                <strong>{row().title}</strong>
                <small>{meta()}</small>
              </div>
            </div>
            <Show when={!props.onOpen}>
              <div class={styles.files}>
                <Show when={files().length} fallback="—">
                  <Tooltip
                    label={files()
                      .map((f) => fileName(f.path))
                      .join(" · ")}
                    render={(trigger) => (
                      <span
                        {...trigger}
                        aria-label={"관련 파일 " + files().length + "개"}
                        tabindex="0"
                      >
                        <span class={styles.glyph} innerHTML={attachment} />
                        {files().length}개
                      </span>
                    )}
                  />
                </Show>
              </div>
            </Show>
            <div class={styles.channel}>
              <Switch
                fallback={
                  <span class={styles.clip}>
                    {row().target?.kind === "unassigned" ? "—" : row().channel || "—"}
                  </span>
                }
              >
                <Match when={!props.onOpen && entry()?.verdict.kind === "attach"}>
                  <Tooltip
                    label="기존 항목의 채널은 변경할 수 없어요"
                    render={(trigger) => (
                      <span {...trigger} aria-label={row().channel + " 고정"} tabindex="0">
                        <span class={styles.clip}>{row().channel}</span>
                        <span class={styles.glyph} innerHTML={lock} />
                      </span>
                    )}
                  />
                </Match>
                <Match when={canPick() && row().category !== "excluded"}>
                  <button
                    type="button"
                    data-tone={blocked() ? "warning" : undefined}
                    onClick={(e) => props.onMove(row(), e.currentTarget)}
                  >
                    <Show when={blocked()}>
                      <Icon name="warning" size={14} />
                    </Show>
                    <span class={styles.clip}>{blocked() ? "채널 지정" : row().channel}</span>
                    <Icon name="chevronDown" size={14} />
                  </button>
                </Match>
                <Match when={blocked()}>
                  <StatusChip status="unassigned" />
                </Match>
              </Switch>
            </div>
            <div class={styles.verdict}>
              <Switch
                fallback={
                  <span data-tone="neutral">
                    <Icon name="add" size={14} />
                    새로 저장
                  </span>
                }
              >
                <Match when={failed()}>{(status) => <Failure status={status()} />}</Match>
                <Match when={row().category === "cancelled"}>
                  <StatusChip status="cancelled" />
                </Match>
                <Match when={row().category === "skipped"}>
                  <span data-tone="neutral">
                    <Icon name="hide" size={14} />
                    {entry() ? skipReason(entry()!) : "짝 없는 파일"}
                  </span>
                </Match>
                <Match when={row().category === "excluded"}>
                  <span data-tone="neutral">
                    <Icon name="close" size={14} />
                    제외됨
                  </span>
                  <Show when={!props.onOpen}>
                    <Button size="sm" variant="ghost" onClick={() => props.onRestore(entry()!.id)}>
                      복원
                    </Button>
                  </Show>
                </Match>
                <Match when={row().category === "attach"}>
                  <StatusChip
                    status="attach"
                    label={props.onOpen ? "연결 완료" : "기존 항목 연결"}
                  />
                </Match>
                <Match when={item()}>
                  <StatusChip status="saved" label="저장 완료" />
                </Match>
              </Switch>
            </div>
            <Show when={props.onOpen}>
              <div>
                <Show when={item()}>
                  {(id) => (
                    <Button
                      variant="outline"
                      size="sm"
                      icon="play"
                      onClick={() => props.onOpen?.(id())}
                    >
                      열기
                    </Button>
                  )}
                </Show>
              </div>
            </Show>
          </div>
        );
      }}
    </For>
  );
}
