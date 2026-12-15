import { For, Show, createSignal, onSettled } from "solid-js";
import { Input } from "@ui-sdk/solid/input";
import type { Target } from "../desktop/bindings";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverItem, PopoverSeparator } from "../ui/components/popover";
import field from "../ui/components/field.module.css";
import styles from "./entry-table.module.css";
import { channelName, targetKey, type PlanActions } from "./plan";

export interface Picker {
  anchor: HTMLElement;
  ids: number[];
  from?: Target;
  group?: boolean;
}
export function ChannelPicker(props: {
  actions: PlanActions;
  picker: Picker;
  onClose: () => void;
  onMove: (target: Target) => void;
}) {
  const [page, setPage] = createSignal<
    "채널 변경" | "채널 합치기" | "새 채널 만들기" | "이름 변경"
  >();
  const [query, setQuery] = createSignal("");
  const source = () => props.picker.from;
  const proposed = () => {
    const target = source();
    return target?.kind === "new" ? target : undefined;
  };
  const choices = (kind: Target["kind"]) => {
    const from = source();
    return props.actions.targets.filter(
      (t) =>
        t.kind === kind &&
        (!from || targetKey(t) !== targetKey(from)) &&
        channelName(t, props.actions.channels).toLowerCase().includes(query().trim().toLowerCase()),
    );
  };
  const menu = () => props.picker.group && !page();
  function search() {
    let input: HTMLInputElement | undefined;
    onSettled(() => input?.focus());
    return (
      <div class={styles.query}>
        <Input
          class={field.input}
          ref={(el: HTMLInputElement) => (input = el)}
          placeholder="채널 검색"
          aria-label="채널 검색"
          value={query()}
          onValueChange={setQuery}
        />
      </div>
    );
  }
  return (
    <Popover
      open
      anchor={props.picker.anchor}
      align={props.picker.group ? "start" : "end"}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={page() ?? (menu() ? "채널 관리" : "채널 변경")}
      onBack={
        page()
          ? () =>
              setPage(
                page() === "새 채널 만들기" && props.picker.group
                  ? proposed()
                    ? "채널 합치기"
                    : "채널 변경"
                  : undefined,
              )
          : undefined
      }
    >
      <Show
        when={menu()}
        fallback={
          <Show
            when={page() === "이름 변경" || page() === "새 채널 만들기"}
            fallback={
              <>
                {search()}
                <For each={["existing", "new"] as const}>
                  {(kind) => (
                    <Show when={choices(kind).length}>
                      <p class={styles.caption}>
                        {kind === "existing" ? "기존 채널" : "새로 만들 채널"}
                      </p>
                      <For each={choices(kind)}>
                        {(target) => (
                          <PopoverItem
                            last
                            icon="people"
                            label={channelName(target, props.actions.channels)}
                            onSelect={() => props.onMove(target)}
                          />
                        )}
                      </For>
                    </Show>
                  )}
                </For>
                <PopoverSeparator />
                <PopoverItem
                  icon="add"
                  label="새 채널 만들기"
                  onSelect={() => setPage("새 채널 만들기")}
                />
              </>
            }
          >
            <NameForm
              focused
              label="채널 이름"
              placeholder={
                page() === "이름 변경" ? (proposed()?.name ?? "채널 이름") : "새 채널 이름"
              }
              submitLabel={page() === "이름 변경" ? "변경" : "만들어 이동"}
              onSubmit={(name) =>
                props.onMove({
                  kind: "new",
                  name,
                  source: page() === "이름 변경" ? (proposed()?.source ?? null) : null,
                })
              }
            />
          </Show>
        }
      >
        <Show when={proposed()}>
          <PopoverItem label="이름 변경" icon="edit" onSelect={() => setPage("이름 변경")} />
        </Show>
        <PopoverItem
          icon="swap"
          label={proposed() ? "채널 합치기" : "채널 변경"}
          onSelect={() => setPage(proposed() ? "채널 합치기" : "채널 변경")}
        />
      </Show>
    </Popover>
  );
}
