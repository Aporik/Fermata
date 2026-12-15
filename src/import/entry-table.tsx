import { For, Show, createMemo, createSignal, flush } from "solid-js";
import type { EntryId, PlanEntry, Target } from "../desktop/bindings";
import { Button, IconButton } from "../ui/components/button";
import { Icon } from "../ui/components/icon";
import { Kbd } from "../ui/components/kbd";
import { ChannelPicker } from "./channel-picker";
import { byPublication, bytes, sidecars, hasFeature, published } from "./format";
import type { PlanActions } from "./plan";
import { Chip } from "./chip";
import styles from "./import-screen.module.css";
import rows from "./entry-table.module.css";

type Mode = { kind: "excluded" } | { kind: "group"; target: Target };
export function EntryTable(props: { entries: PlanEntry[]; mode: Mode; actions: PlanActions }) {
  const items = createMemo(() => props.entries.toSorted(byPublication));
  const excluded = () => props.mode.kind === "excluded";
  const unassigned = () => props.mode.kind === "group" && props.mode.target.kind === "unassigned";
  const [selected, setSelected] = createSignal(new Set<EntryId>());
  const [active, setActive] = createSignal<EntryId>();
  const [picker, setPicker] = createSignal<{ anchor: HTMLElement; entries: PlanEntry[] }>();
  let anchor: EntryId | undefined;
  let list: HTMLUListElement | undefined;
  const selection = createMemo(() => items().filter((entry) => selected().has(entry.id)));
  const focused = createMemo(() => items().find((entry) => entry.id === active()) ?? items()[0]);
  const allOrSelected = () => (selection().length ? selection() : items());
  const movable = (entries: PlanEntry[]) =>
    entries.filter((entry) => entry.verdict.kind === "ready");
  const indexOf = (id: EntryId | undefined) => items().findIndex((entry) => entry.id === id);
  function clear() {
    anchor = undefined;
    setSelected(new Set<EntryId>());
  }
  function focus(index: number) {
    const next = items()[Math.min(index, items().length - 1)];
    if (next) list?.querySelector<HTMLButtonElement>(`[data-row="${next.id}"]`)?.focus();
  }
  function range(to: number, from: number) {
    const i = indexOf(anchor);
    const start = i < 0 ? from : i;
    anchor = items()[start]?.id;
    setSelected(
      new Set(
        items()
          .slice(Math.min(start, to), Math.max(start, to) + 1)
          .map((e) => e.id),
      ),
    );
  }
  function toggle(entry: PlanEntry, shift: boolean) {
    if (shift) return range(indexOf(entry.id), indexOf(focused()?.id));
    anchor = entry.id;
    const next = new Set(selected());
    if (next.has(entry.id)) next.delete(entry.id);
    else next.add(entry.id);
    setSelected(next);
  }
  async function apply(action: Promise<boolean>) {
    const index = indexOf(focused()?.id);
    if (!(await action)) return;
    clear();
    flush();
    if (list?.isConnected) focus(index);
  }
  function exclude(entries: PlanEntry[]) {
    if (!props.actions.busy)
      void apply(
        props.actions.exclude(
          entries.map((e) => e.id),
          !excluded(),
        ),
      );
  }
  function move(button: HTMLElement, entries: PlanEntry[]) {
    const available = movable(entries);
    if (!excluded() && available.length && !props.actions.busy)
      setPicker({ anchor: button, entries: available });
  }
  function keydown(event: KeyboardEvent, entry: PlanEntry, button: HTMLElement) {
    if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing || picker()) return;
    const key = event.key.toLowerCase();
    const delta =
      key === "arrowup" || key === "k" ? -1 : key === "arrowdown" || key === "j" ? 1 : 0;
    const entries = selection().length ? selection() : [entry];
    if (delta) {
      const index = indexOf(entry.id);
      const next = Math.max(0, Math.min(items().length - 1, index + delta));
      if (event.shiftKey) range(next, index);
      else anchor = items()[next]?.id;
      focus(next);
    } else if (key === "escape") clear();
    else if (key === "x") {
      if (!event.repeat) exclude(entries);
    } else if (key === "m") move(button, entries);
    else return;
    event.preventDefault();
  }
  return (
    <div class={rows.table}>
      <div class={rows.tools}>
        <Show when={unassigned()}>
          <Chip kind="warning" label={`먼저 정해 주세요 · ${items().length}개`} />
        </Show>
        <Show when={excluded()}>
          <strong>제외한 영상 {items().length}개</strong>
        </Show>
        <Button
          size="sm"
          variant="ghost"
          icon="select"
          onClick={() => {
            if (selection().length === items().length) clear();
            else setSelected(new Set(items().map((entry) => entry.id)));
          }}
        >
          {selection().length === items().length ? "선택 해제" : "전체 선택"}
        </Button>
        <Show
          when={selection().length > 0}
          fallback={
            <span class={rows.hints}>
              <Kbd>Shift</Kbd> 범위 선택{" "}
              <Show when={!excluded()}>
                <Kbd>M</Kbd> 이동
              </Show>{" "}
              <Kbd>X</Kbd> {excluded() ? "복원" : "제외"}
            </span>
          }
        >
          <span>{selection().length}개 선택</span>
        </Show>
        <span class={styles.spacer} />
        <Show when={unassigned() || selection().length > 0}>
          <Button
            size="sm"
            icon={excluded() ? "restore" : "close"}
            variant="ghost"
            disabled={props.actions.busy}
            onClick={() => exclude(allOrSelected())}
          >
            {selection().length ? "선택" : "모두"} {excluded() ? "복원" : "제외"}
          </Button>
          <Show when={!excluded()}>
            <Button
              size="sm"
              icon="swap"
              trailingIcon="chevronDown"
              disabled={props.actions.busy || !movable(allOrSelected()).length}
              onClick={(event) => move(event.currentTarget, allOrSelected())}
            >
              {selection().length ? "선택 이동" : "모두 배정"}
            </Button>
          </Show>
        </Show>
      </div>
      <ul
        ref={(el) => {
          list = el;
        }}
        class={rows.list}
      >
        <For each={items()} keyed={(entry) => entry.id}>
          {(entry) => (
            <li class={rows.row} data-selected={selected().has(entry().id) || undefined}>
              <button
                type="button"
                class={rows.pick}
                data-row={entry().id}
                aria-pressed={selected().has(entry().id) ? "true" : "false"}
                aria-keyshortcuts="ArrowUp ArrowDown Shift+ArrowUp Shift+ArrowDown M X Escape"
                tabindex={focused()?.id === entry().id ? 0 : -1}
                onFocus={() => setActive(entry().id)}
                onClick={(event) => toggle(entry(), event.shiftKey)}
                onKeyDown={(event) => keydown(event, entry(), event.currentTarget)}
              >
                <span class={rows.check}>
                  <Show when={selected().has(entry().id)}>
                    <Icon name="check" size={14} />
                  </Show>
                </span>
                <Chip kind={entry().verdict.kind === "attach" ? "attach" : "ready"} />
                <span class={styles.title} title={entry().media}>
                  {entry().title}
                </span>
                <span class={rows.badges}>
                  <For each={sidecars}>
                    {(feature) => (
                      <Show when={hasFeature(entry(), feature.kind)}>
                        <span class={rows.badge} title={feature.label} aria-label={feature.label}>
                          <Icon name={feature.icon} size={15} />
                        </span>
                      </Show>
                    )}
                  </For>
                </span>
                <span class={rows.date}>{published(entry().published) || "—"}</span>
                <span class={rows.size}>{bytes(entry().size)}</span>
              </button>
              <Show when={!excluded()}>
                <IconButton
                  icon="swap"
                  size="sm"
                  label="채널 이동"
                  keys="M"
                  aria-disabled={
                    props.actions.busy || entry().verdict.kind === "attach" ? "true" : undefined
                  }
                  onClick={(event) => move(event.currentTarget, [entry()])}
                />
              </Show>
              <IconButton
                icon={excluded() ? "restore" : "close"}
                size="sm"
                label={excluded() ? "복원" : "제외"}
                keys="X"
                aria-disabled={props.actions.busy ? "true" : undefined}
                onClick={() => exclude([entry()])}
              />
            </li>
          )}
        </For>
      </ul>
      <Show when={picker()}>
        {(current) => (
          <ChannelPicker
            actions={props.actions}
            anchor={current().anchor}
            from={props.mode.kind === "group" ? props.mode.target : { kind: "unassigned" }}
            onClose={() => {
              const el = current().anchor;
              setPicker(undefined);
              el.focus();
            }}
            onMove={(target) => {
              const ids = current().entries.map((e) => e.id);
              setPicker(undefined);
              void apply(props.actions.move(ids, target));
            }}
          />
        )}
      </Show>
    </div>
  );
}
