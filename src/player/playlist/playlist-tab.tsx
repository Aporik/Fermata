import { createEffect, createMemo, For, Show } from "solid-js";
import type { ItemId } from "../../desktop/bindings";
import { OrganizeMenuItems } from "../../organize/menu-items";
import type { Organizer } from "../../organize/organizer";
import { IconButton } from "../../ui/components/button";
import { DragHandle } from "../../ui/components/drag-handle";
import { Icon, type IconName } from "../../ui/components/icon";
import { MenuItem, MenuSeparator } from "../../ui/components/menu";
import { SidePanelTab } from "../../ui/layout/side-panel";
import { VideoRow } from "../../ui/layout/video-row";
import { MultiviewMenuItem } from "../multiview/menu-item";
import {
  cycleRepeat,
  switchTo,
  toggleShuffle,
  type Context,
  type Entry,
  type Playlist,
} from "./playlist";
import styles from "./playlist.module.css";

const icons: Record<Context["kind"], IconName> = {
  playlist: "playlist",
  channel: "film",
  search: "search",
  video: "film",
};

const repeats = {
  off: { label: "반복 안 함", icon: "repeat" },
  list: { label: "목록 반복", icon: "repeat" },
  one: { label: "한 영상 반복", icon: "repeatOne" },
} as const;

/** `재생목록`: the list Watch was opened from, which plays one occurrence after another. */
export function PlaylistTab(props: {
  state: Playlist;
  organizer: Organizer;
  /** The panel shows its tabs, which scrolling into view needs. */
  onScreen: boolean;
  /** Opens an item in the default player. */
  onOpenOutside: (item: ItemId) => void;
}) {
  let list: HTMLOListElement | undefined;
  // The playing occurrence stays in sight as playback moves along the list, but not as the person
  // moves its rows, which changes the state too.
  const turn = createMemo(() => props.state.turn);
  const shuffled = createMemo(() => props.state.shuffled);
  createEffect(
    () => ({ turn: turn(), shuffled: shuffled(), onScreen: props.onScreen }),
    () => {
      list?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
    },
  );
  const movable = () =>
    props.state.own?.manual && !props.state.shuffled && props.state.order.length > 1;

  /** Saves the new order in the person's list, which the rows follow. */
  function move(from: number, to: number) {
    const own = props.state.own;
    if (!own) return;
    const items = props.state.order.flatMap((index) => props.state.entries[index].item ?? []);
    items.splice(to, 0, ...items.splice(from, 1));
    props.organizer.arrange(own.id, items);
  }

  return (
    <SidePanelTab value="playlist">
      <header class={styles.header}>
        <Show when={props.state.href} fallback={<ListName state={props.state} />}>
          {(href) => (
            <a class={styles.open} href={href()}>
              <ListName state={props.state} />
            </a>
          )}
        </Show>
        <IconButton
          icon={repeats[props.state.repeat].icon}
          label={repeats[props.state.repeat].label}
          size="sm"
          active={props.state.repeat !== "off"}
          onClick={cycleRepeat}
        />
        <IconButton
          icon="shuffle"
          label={props.state.shuffled ? "셔플 끄기" : "셔플"}
          size="sm"
          active={props.state.shuffled}
          onClick={toggleShuffle}
        />
      </header>
      <ol ref={(element) => (list = element)} class={styles.rows}>
        <For each={props.state.order}>
          {(index, place) => {
            const entry = () => props.state.entries[index];
            const failed = () => !entry().play || props.state.failed.includes(index);
            const current = () => place() === props.state.at;
            return (
              <VideoRow
                size="compact"
                lead={
                  <>
                    <Show when={movable()}>
                      <DragHandle label={entry().title} onMove={move} />
                    </Show>
                    <span class={styles.place}>
                      <Show when={current()} fallback={place() + 1}>
                        <Icon name="play" size={12} />
                      </Show>
                    </span>
                  </>
                }
                current={current()}
                dim={failed() || props.state.empty.includes(index)}
                title={entry().title}
                meta={<Show when={entry().channel}>{(name) => <span>{name()}</span>}</Show>}
                image={entry().image}
                onOpen={failed() ? undefined : () => switchTo(place())}
                menu={
                  entry().item === null
                    ? undefined
                    : () => (
                        <EntryMenuItems
                          entry={entry()}
                          onOpenOutside={props.onOpenOutside}
                          onTakeOut={
                            props.state.own && !current()
                              ? (item) => props.organizer.put(props.state.own!.id, [item], false)
                              : undefined
                          }
                        />
                      )
                }
              />
            );
          }}
        </For>
      </ol>
    </SidePanelTab>
  );
}

function ListName(props: { state: Playlist }) {
  return (
    <>
      <Icon name={icons[props.state.kind]} />
      <h2>{props.state.name}</h2>
      <span class={styles.count}>
        {props.state.at + 1} / {props.state.order.length}
      </span>
    </>
  );
}

function EntryMenuItems(props: {
  entry: Entry;
  onOpenOutside: (item: ItemId) => void;
  /** Takes the item out of the person's list. */
  onTakeOut?: (item: ItemId) => void;
}) {
  return (
    <Show when={props.entry.item}>
      {(item) => (
        <>
          <Show when={props.entry.play?.online === false}>
            <MultiviewMenuItem item={item()} title={props.entry.title} />
          </Show>
          <OrganizeMenuItems item={item()} alone={!props.entry.play || props.entry.play.online} />
          <Show when={props.entry.play?.online === false}>
            <MenuItem icon="play" onSelect={() => props.onOpenOutside(item())}>
              기본 플레이어로 열기
            </MenuItem>
          </Show>
          <Show when={props.onTakeOut}>
            {(takeOut) => (
              <>
                <MenuSeparator />
                <MenuItem icon="close" onSelect={() => takeOut()(item())}>
                  재생목록에서 제거
                </MenuItem>
              </>
            )}
          </Show>
        </>
      )}
    </Show>
  );
}
