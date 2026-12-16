import { createMemo, createSignal, For, Show, onSettled, flush } from "solid-js";
import type { ImportPlan, Target } from "../desktop/bindings";
import { Avatar } from "../ui/components/avatar";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Icon, type IconName } from "../ui/components/icon";
import { Kbd } from "../ui/components/kbd";
import { Progress } from "../ui/components/progress";
import { StatusChip, type Tone } from "../ui/components/status";
import { ChannelPicker, type Picker } from "./channel-picker";
import { Check, EntryTable, selectable } from "./entry-table";
import { bytes } from "./format";
import {
  channelName,
  rowsOf,
  tally,
  targetKey,
  type Category,
  type PlanActions,
  type Row,
  type Statuses,
} from "./plan";
import styles from "./entry-table.module.css";

interface Result {
  statuses: Statuses;
  onOpen: (item: string) => void;
  onReview: (paths: string[]) => void;
  onFinish: () => void;
}
interface Facet {
  key: Category | "all";
  name: string;
  icon: IconName;
  tone?: Tone;
}
const facets: Facet[] = [
  { key: "all", name: "전체 항목", icon: "multiview" },
  { key: "failed", name: "실패", icon: "error", tone: "danger" },
  { key: "cancelled", name: "취소됨", icon: "close" },
  { key: "unassigned", name: "채널 미지정", icon: "warning", tone: "warning" },
  { key: "ready", name: "저장 완료", icon: "saved", tone: "success" },
  { key: "attach", name: "기존 항목 연결", icon: "link", tone: "info" },
  { key: "skipped", name: "건너뜀", icon: "hide" },
  { key: "excluded", name: "제외됨", icon: "unlink" },
];
export function PlanView(props: {
  active?: boolean;
  plan: ImportPlan;
  scanning: boolean;
  archive: string;
  actions: PlanActions;
  onStart?: () => void;
  onPick?: (folder: boolean, onPicked: () => void) => void;
  result?: Result;
}) {
  const [filter, setFilter] = createSignal("all");
  const [query, setQuery] = createSignal("");
  const [selected, setSelected] = createSignal(new Set<number>());
  const [picker, setPicker] = createSignal<Picker>();
  let anchor: number | undefined;
  let search: HTMLInputElement | undefined,
    list: HTMLDivElement | undefined,
    moveButton: HTMLElement | undefined;
  const rows = createMemo(() => rowsOf(props.plan, props.actions.channels, props.result?.statuses));
  const counts = createMemo(() => tally(rows()));
  const total = () => counts().ready + counts().attach;
  const size = createMemo(() =>
    bytes(rows().reduce((sum, row) => sum + (row.entry?.size ?? 0), 0)),
  );
  const visibleFacets = createMemo(() =>
    facets.filter(
      (f) =>
        f.key === "all" ||
        (f.key === "ready" ? !!props.result && counts().ready > 0 : counts()[f.key] > 0),
    ),
  );
  const groups = createMemo(() => props.plan.groups.filter((g) => g.target.kind !== "unassigned"));
  const name = (t: Target) => channelName(t, props.actions.channels);
  const active = createMemo(
    () =>
      visibleFacets().find((f) => f.key === filter()) ??
      groups()
        .map((g) => ({ key: targetKey(g.target), name: name(g.target) }))
        .find((g) => g.key === filter()) ??
      facets[0],
  );
  const shown = createMemo(() => {
    const q = query().trim().toLowerCase(),
      key = active().key;
    return rows().filter(
      (row) =>
        (key === "all" || row.category === key || (row.target && targetKey(row.target) === key)) &&
        (!q || [row.title, row.path, row.channel].some((s) => s.toLowerCase().includes(q))),
    );
  });
  const choices = createMemo(() => shown().flatMap((row) => selectable(row) ?? []));
  const picked = createMemo(() => choices().filter((e) => selected().has(e.id)));
  const restore = () => picked().every((e) => e.excluded);
  const movable = () => picked().every((e) => e.verdict.kind !== "attach" && !e.excluded);
  function clear() {
    anchor = undefined;
    setSelected(new Set<number>());
    setPicker(undefined);
  }
  function jump(key: string) {
    clear();
    setFilter(key);
    setQuery("");
    list?.scrollTo(0, 0);
  }
  function pick(id: number, shift: boolean) {
    const next = new Set(selected());
    const first = choices().findIndex((e) => e.id === anchor);
    const last = choices().findIndex((e) => e.id === id);
    if (shift && first >= 0) {
      for (const e of choices().slice(Math.min(first, last), Math.max(first, last) + 1))
        next.add(e.id);
    } else {
      if (next.has(id)) next.delete(id);
      else next.add(id);
      anchor = id;
    }
    setSelected(next);
  }
  function toggle() {
    const exclude = !restore();
    if (
      props.actions.exclude(
        picked().map((e) => e.id),
        exclude,
      )
    )
      clear();
  }
  function move(row: Row, anchor: HTMLElement) {
    if (row.entry) setPicker({ anchor, from: row.target, ids: [row.entry.id] });
  }
  function bulk() {
    if (moveButton && movable()) setPicker({ anchor: moveButton, ids: picked().map((e) => e.id) });
  }
  function onKey(e: KeyboardEvent) {
    if (
      e.defaultPrevented ||
      props.active === false ||
      props.scanning ||
      picker() ||
      e.ctrlKey ||
      e.metaKey ||
      e.altKey ||
      e.isComposing ||
      e.repeat ||
      document.querySelector('[role="dialog"]')
    )
      return;
    if (e.target instanceof HTMLInputElement) {
      if (e.key === "Escape") e.target.blur();
      return;
    }
    if (e.key === "/") {
      clear();
      flush();
      search?.focus();
    } else if (!selected().size) return;
    else if (e.key === "Escape") clear();
    else if (e.key.toLowerCase() === "x") toggle();
    else if (e.key.toLowerCase() === "m") bulk();
    else return;
    e.preventDefault();
  }
  onSettled(() => {
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
  const outcome = () =>
    counts().failed
      ? total()
        ? "일부 파일을 가져오지 못했어요"
        : "파일을 가져오지 못했어요"
      : counts().cancelled
        ? total()
          ? "일부 파일의 가져오기를 취소했어요"
          : "가져오기가 취소됐어요"
        : "가져오기가 끝났어요";
  return (
    <>
      <Show when={props.result}>
        <div class={styles.summary}>
          <div
            data-tone={
              counts().failed
                ? total()
                  ? "warning"
                  : "danger"
                : counts().cancelled
                  ? "neutral"
                  : "success"
            }
          >
            <Icon
              name={counts().failed ? "warning" : counts().cancelled ? "close" : "saved"}
              size={28}
            />
          </div>
          <div>
            <h2>{outcome()}</h2>
            <p>
              저장 {counts().ready} · 연결 {counts().attach} · 실패 {counts().failed} · 취소{" "}
              {counts().cancelled} · 건너뜀 {counts().skipped} · 제외 {counts().excluded}
            </p>
          </div>
          <Show when={counts().failed}>
            <Button
              variant="outline"
              size="sm"
              trailingIcon="chevronRight"
              onClick={() => jump("failed")}
            >
              <StatusChip status="failed" label="실패 항목 보기" />
            </Button>
          </Show>
        </div>
      </Show>
      <div class={styles.workspace} data-result={props.result ? "" : undefined}>
        <aside>
          <div class={styles.archive}>
            <strong title={props.archive}>
              <Icon name="folder" />
              <span class={styles.clip}>{props.archive}</span>
            </strong>
            <p>
              미디어 {rows().length - props.plan.orphans.length}개 · {size()}
            </p>
          </div>
          <For each={visibleFacets()}>
            {(facet) => (
              <button
                type="button"
                class={styles.facet}
                aria-pressed={active().key === facet.key ? "true" : "false"}
                data-tone={facet.tone ?? "neutral"}
                onClick={() => jump(facet.key)}
              >
                <Icon name={facet.icon} />
                {facet.name}
                <span>{facet.key === "all" ? rows().length : counts()[facet.key]}</span>
              </button>
            )}
          </For>
          <Show when={groups().length}>
            <h3>채널별 보기</h3>
            <For each={groups()} keyed={(g) => targetKey(g.target)}>
              {(group) => {
                const ids = () =>
                  group()
                    .entries.filter((e) => e.verdict.kind !== "attach")
                    .map((e) => e.id);
                return (
                  <div class={styles.group}>
                    <button
                      type="button"
                      class={styles.facet}
                      aria-pressed={active().key === targetKey(group().target) ? "true" : "false"}
                      onClick={() => jump(targetKey(group().target))}
                    >
                      <Avatar name={name(group().target)} size="xs" />
                      <span class={styles.clip} title={name(group().target)}>
                        {name(group().target)}
                      </span>
                      <Show when={!props.result && group().target.kind === "new"}>
                        <small>신규</small>
                      </Show>
                      <span>{group().entries.length}</span>
                    </button>
                    <Show when={!props.result && !props.scanning && ids().length}>
                      <IconButton
                        size="sm"
                        icon="more"
                        label={name(group().target) + " 관리"}
                        onClick={(e) =>
                          setPicker({
                            anchor: e.currentTarget,
                            group: true,
                            ids: ids(),
                            from: group().target,
                          })
                        }
                      />
                    </Show>
                  </div>
                );
              }}
            </For>
          </Show>
          <Show when={!props.result && !props.scanning}>
            <div class={styles.repick}>
              <Button
                icon="folder"
                size="sm"
                variant="ghost"
                disabled={props.actions.busy}
                onClick={() => props.onPick?.(true, () => jump("all"))}
              >
                폴더 선택
              </Button>
              <Button
                icon="fileText"
                size="sm"
                variant="ghost"
                disabled={props.actions.busy}
                onClick={() => props.onPick?.(false, () => jump("all"))}
              >
                파일 선택
              </Button>
            </div>
          </Show>
        </aside>
        <section class={styles.table}>
          <header class={styles.toolbar}>
            <Show
              when={!props.scanning}
              fallback={
                <div class={styles.scan}>
                  <Progress
                    value={null}
                    label={"파일을 찾고 있어요 · " + rows().length + "개 발견"}
                  />
                </div>
              }
            >
              <Show
                when={selected().size}
                fallback={
                  <>
                    <h2 class={styles.clip}>{active().name}</h2>
                    <span>{shown().length}</span>
                    <label class={styles.search}>
                      <Icon name="search" />
                      <input
                        type="search"
                        ref={(el) => (search = el)}
                        aria-label="파일 또는 채널 검색"
                        placeholder="파일 또는 채널 검색"
                        value={query()}
                        onInput={(e) => {
                          setQuery(e.currentTarget.value);
                          list?.scrollTo(0, 0);
                        }}
                      />
                      <Kbd>/</Kbd>
                    </label>
                  </>
                }
              >
                <IconButton label="선택 해제" size="sm" icon="close" onClick={clear} />
                <strong>{selected().size}개 선택</strong>
                <Button
                  size="sm"
                  variant="outline"
                  ref={(el: HTMLElement) => (moveButton = el)}
                  icon="swap"
                  trailingIcon="chevronDown"
                  disabled={!movable()}
                  onClick={bulk}
                >
                  채널 변경
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  icon={restore() ? "restore" : "close"}
                  onClick={toggle}
                >
                  {restore() ? "복원" : "제외"}
                </Button>
              </Show>
            </Show>
          </header>
          <div class={styles.list} ref={(el) => (list = el)}>
            <div class={styles.columns}>
              <Show when={!props.result}>
                <div>
                  <Show when={!props.scanning}>
                    <Check
                      label="전체 선택"
                      checked={!!choices().length && selected().size === choices().length}
                      partial={!!selected().size && selected().size < choices().length}
                      disabled={!choices().length}
                      onPick={() => {
                        if (selected().size === choices().length) clear();
                        else setSelected(new Set(choices().map((e) => e.id)));
                      }}
                    />
                  </Show>
                </div>
              </Show>
              <span>파일 이름</span>
              <Show when={!props.result}>
                <span>관련 파일</span>
              </Show>
              <span>채널</span>
              <span>{props.result ? "처리 결과" : "처리 방식"}</span>
            </div>
            <EntryTable
              rows={shown()}
              selected={selected()}
              scanning={props.scanning}
              onPick={pick}
              onMove={move}
              onRestore={(id) => {
                if (props.actions.exclude([id], false)) clear();
              }}
              onOpen={props.result?.onOpen}
            />
            <Show when={!shown().length && !props.scanning}>
              <Empty icon="search" title="표시할 파일이 없어요">
                다른 파일이나 채널을 찾아보세요.
              </Empty>
            </Show>
          </div>
        </section>
        <Show when={!props.scanning}>
          <div class={styles.dock}>
            <Show
              when={props.result}
              fallback={
                <>
                  <span>
                    새로 저장 {counts().ready} · 기존 연결 {counts().attach} · 건너뜀{" "}
                    {counts().skipped}
                  </span>
                  <Show when={counts().unassigned}>
                    <Button
                      variant="ghost"
                      trailingIcon="chevronRight"
                      onClick={() => jump("unassigned")}
                    >
                      <StatusChip
                        status="unassigned"
                        label={"채널 미지정 " + counts().unassigned + "개"}
                      />
                    </Button>
                  </Show>
                  <Button
                    variant="primary"
                    disabled={props.actions.busy || !!counts().unassigned || !total()}
                    onClick={() => props.onStart?.()}
                  >
                    {total()}개 가져오기
                  </Button>
                </>
              }
            >
              {(result) => (
                <>
                  <Show when={counts().excluded}>
                    <Button
                      variant="ghost"
                      icon="restore"
                      disabled={props.actions.busy}
                      onClick={() =>
                        result().onReview(
                          rows()
                            .filter((row) => row.category === "excluded")
                            .flatMap((row) => [
                              row.path,
                              ...(row.entry?.sidecars.map((s) => s.path) ?? []),
                            ]),
                        )
                      }
                    >
                      제외한 {counts().excluded}개 다시 검토
                    </Button>
                  </Show>
                  <Button
                    variant="primary"
                    icon="add"
                    disabled={props.actions.busy}
                    onClick={() => result().onFinish()}
                  >
                    다른 파일 가져오기
                  </Button>
                </>
              )}
            </Show>
          </div>
        </Show>
      </div>
      <Show when={picker()}>
        {(p) => (
          <ChannelPicker
            picker={p()}
            actions={props.actions}
            onClose={() => setPicker(undefined)}
            onMove={(target) => {
              if (props.actions.move(p().ids, target)) {
                if (p().group) jump(targetKey(target));
                else clear();
              }
            }}
          />
        )}
      </Show>
    </>
  );
}
