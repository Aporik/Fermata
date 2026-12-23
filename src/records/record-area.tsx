import type { JSX } from "@solidjs/web";
import { createMemo, Show } from "solid-js";
import { Button, ButtonPlace } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SearchField } from "../ui/components/field";
import { ChoiceMenu } from "../ui/components/menu";
import { ControlBarSkeleton, ListArea, ListBar } from "../ui/layout/list-bar";
import { createRowSelection, type RowSelection } from "../ui/layout/row-selection";
import styles from "./record-area.module.css";
import type { Narrowing } from "./view";

/** What every tab is narrowed to, and how to change it. */
export interface Narrow extends Narrowing {
  channels: { value: string; label: string }[];
  change: (to: Partial<Narrowing>) => void;
}

const everyChannel = { value: "", label: "모든 채널" };

/** The search, the order and the selection of one tab above its list. */
export function RecordArea<T, S extends string>(props: {
  narrow: Narrow;
  sort: S;
  sorts: { value: S; label: string }[];
  onSort: (sort: S) => void;
  /** What the list shows. */
  items: T[];
  key: (item: T) => string;
  /** What to do with the chosen ones. Each action calls `end` once it is done. */
  actions: (chosen: () => T[], end: () => void) => JSX.Element;
  children: (selection: RowSelection) => JSX.Element;
}) {
  let keepBar = (change: () => void) => change();
  const keys = createMemo(() => props.items.map((item) => props.key(item)));
  const selection = createRowSelection({ keys });
  const chosen = createMemo(() =>
    props.items.filter((_, at) => selection.chosen()?.has(keys()[at])),
  );

  function narrow(to: Partial<Narrowing>) {
    keepBar(() => {
      // What left the list would stay chosen out of sight.
      if (selection.chosen()) selection.setChosen(new Set<string>());
      props.narrow.change(to);
    });
  }

  return (
    <ListArea ref={(keep) => (keepBar = keep)}>
      {(bar) => (
        <>
          <ListBar
            ref={bar}
            chosen={selection.chosen()}
            all={keys()}
            onChoose={selection.setChosen}
            actions={(end) => props.actions(chosen, end)}
          >
            <div class={styles.search}>
              <SearchField
                label="기록 검색"
                placeholder="기록, 영상, 채널 검색"
                value={props.narrow.query}
                onInput={(query) => narrow({ query })}
              />
            </div>
            <div class={styles.sort}>
              <ChoiceMenu
                value={props.sort}
                options={props.sorts}
                onChange={(sort) => keepBar(() => props.onSort(sort))}
              />
            </div>
            <Show when={props.narrow.channels.length > 1}>
              <div class={styles.channel}>
                <ChoiceMenu
                  value={props.narrow.channel}
                  options={[everyChannel, ...props.narrow.channels]}
                  onChange={(channel) => narrow({ channel })}
                />
              </div>
            </Show>
          </ListBar>
          <div class={styles.list}>
            <Show
              when={props.items.length > 0}
              fallback={
                <Empty
                  icon="search"
                  title="찾은 기록이 없어요"
                  action={
                    <Button onClick={() => narrow({ query: "", channel: "" })}>모두 보기</Button>
                  }
                />
              }
            >
              {props.children(selection)}
            </Show>
          </div>
        </>
      )}
    </ListArea>
  );
}

/** Holds the place of a `RecordArea` while the records are read. */
export function RecordAreaSkeleton(props: { children: JSX.Element }) {
  return (
    <>
      <ControlBarSkeleton selects>
        <span class={[styles.search, styles.place]} />
        <ButtonPlace icon="chevronDown" size="lg">
          최신순
        </ButtonPlace>
      </ControlBarSkeleton>
      <div class={styles.list}>{props.children}</div>
    </>
  );
}
